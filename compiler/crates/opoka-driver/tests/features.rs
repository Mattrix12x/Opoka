//! What a processor has beyond every one of its kind: programs ask it, and two other sources have to say the same.

use opoka_codegen_llvm as llvm;
use opoka_link::{runner, Tools};
use opoka_target::{Arch, Target, FEATURES};
use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("opc-features-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("writable");
        Dir(dir)
    }
    fn write(&self, name: &str, text: &str) -> String {
        let path = self.0.join(name);
        std::fs::write(&path, text).expect("writable");
        path.to_str().expect("UTF-8").into()
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn opc(args: &[&str]) -> (i32, String) {
    let done = Command::new(env!("CARGO_BIN_EXE_opc")).env("OPC_CACHE", "off").args(args).output().expect("opc runs");
    (done.status.code().expect("a status"), String::from_utf8([done.stdout, done.stderr].concat()).expect("UTF-8"))
}

/// A program that prints the names of all features that its processor has.
fn asking() -> String {
    let mut text = String::from("use core.arch;\nuse std.io;\n\nfn main() effects [io] {\n");
    let names: BTreeSet<&str> = FEATURES.iter().map(|f| f.name).collect();
    for name in names {
        let _ = writeln!(text, "    if arch.has_feature(\"{name}\") {{\n        io.println(f\"{name}\");\n    }}");
    }
    text + "}\n"
}

fn list(text: &str) -> BTreeSet<String> {
    text.lines().map(String::from).collect()
}

/// Linux says what the processor has too, and Clang asks it in its own way.
#[test]
fn a_program_and_the_system_agree_about_the_processor() {
    let (dir, host) = (Dir::new("host"), Target::host());
    let file = dir.write("asking.op", &asking());
    // The interpreter uses nothing that only some processors have.
    assert_eq!(opc(&["run", &file]), (0, String::new()));
    let Ok(info) = std::fs::read_to_string("/proc/cpuinfo") else { return println!("not tested: this is no Linux") };
    let (status, said) = opc(&["run", "--native", &file]);
    assert_eq!(status, 0, "{said}");
    let found = list(&said);
    let flags: BTreeSet<&str> = info.lines().filter(|l| l.starts_with("flags") || l.starts_with("Features")).take(1).flat_map(str::split_whitespace).collect();
    let other = |name: &'static str| match (host.arch, name) {
        (Arch::X86_64, "sse3") => "pni",
        (Arch::X86_64, "sse4.1") => "sse4_1",
        (Arch::X86_64, "sse4.2") => "sse4_2",
        (Arch::X86_64, "cmpxchg16b") => "cx16",
        (Arch::X86_64, "lzcnt") => "abm",
        (Arch::X86_64, "sha") => "sha_ni",
        (Arch::X86_64, "avx512bitalg") => "avx512_bitalg",
        (Arch::X86_64, "avx512vpopcntdq") => "avx512_vpopcntdq",
        (Arch::Aarch64, "crc") => "crc32",
        (Arch::Aarch64, "lse") => "atomics",
        (Arch::Aarch64, "rdm") => "asimdrdm",
        (Arch::Aarch64, "dotprod") => "asimddp",
        (Arch::Aarch64, "fp16") => "fphp",
        (Arch::Aarch64, "rcpc") => "lrcpc",
        (_, name) => name,
    };
    let system: BTreeSet<String> = FEATURES.iter().filter(|f| f.arch == host.arch && flags.contains(other(f.name))).map(|f| f.name.into()).collect();
    assert_eq!(found, system, "a program (left) and Linux (right) see another processor");
    if llvm::available().is_ok() {
        let clang: BTreeSet<String> = llvm::cpu(host, "native").expect("it knows this one").features.iter().map(String::from).collect();
        assert_eq!(found, clang, "a program (left) and Clang (right) see another processor");
    }
}

/// QEMU can be each of these processors, and Clang knows what they have.
#[test]
fn a_program_and_clang_agree_about_other_processors() {
    let target = Target::named("aarch64-linux").expect("it is known");
    let there = runner(target, Path::new("")).is_ok_and(|c| c.get_program().to_string_lossy().contains("qemu")) && Tools::of(target).is_ok() && llvm::available().is_ok();
    if !there {
        return println!("not tested: QEMU, Clang or a C compiler for {target} is missing");
    }
    let dir = Dir::new("others");
    let (file, program) = (dir.write("asking.op", &asking()), dir.0.join("asking"));
    assert_eq!(opc(&["build", "--target", target.name, "-o", program.to_str().expect("UTF-8"), &file]), (0, String::new()));
    // Clang leaves out what a maker of processors can leave out, and QEMU 8 has not everything that it should.
    for (name, more, less) in [
        ("cortex-a57", &[][..], &[][..]),
        ("cortex-a76", &[], &[]),
        ("neoverse-n1", &[], &[]),
        ("neoverse-v1", &[], &["bf16"]),
        ("neoverse-n2", &["aes", "sha2", "sha3"], &[]),
    ] {
        let mut c = runner(target, &program).expect("an emulator");
        let out = c.env("QEMU_CPU", name).output().expect("it runs");
        assert!(out.status.success(), "{name}: {}", String::from_utf8_lossy(&out.stderr));
        let found = list(&String::from_utf8_lossy(&out.stdout));
        let clang: BTreeSet<String> = llvm::cpu(target, name).expect("it knows this one").features.iter().map(String::from).collect();
        let (mut only_program, mut only_clang) = (found.difference(&clang), clang.difference(&found));
        assert!(only_program.all(|f| more.contains(&f.as_str())) && only_clang.all(|f| less.contains(&f.as_str())), "{name}: a program finds {found:?}, and Clang says {clang:?}");
        assert!(found.contains("aes") && found.len() >= 3, "{name}: {found:?}");
    }
}
