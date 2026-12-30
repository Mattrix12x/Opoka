//! The compiler in Opoka (`selfhost`) against the one in Rust. All that it writes has to be the same, byte for byte.
//! `selfhost/bootstrap.sh` does the whole way: the compiler compiles itself, twice.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").canonicalize().unwrap()
}
fn opc() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_opc"));
    c.current_dir(root());
    c
}
fn text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr)
}

/// The library and the tables that the compiler in Opoka has inside of it are those of the compiler in Rust.
#[test]
fn it_has_the_same_library() {
    let data = root().join("selfhost/data");
    let mut work = vec![data.join("stdlib")];
    let mut seen = 0;
    while let Some(d) = work.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            if e.path().is_dir() {
                work.push(e.path());
                continue;
            }
            let own = root().join(e.path().strip_prefix(&data).unwrap());
            assert!(std::fs::read(e.path()).unwrap() == std::fs::read(&own).unwrap_or_default(), "{} is not {}: run compiler/port/translate.sh", e.path().display(), own.display());
            seen += 1;
        }
    }
    assert!(seen > 80, "only {seen} modules");
}

/// It is built, and goes through all stages of a few programs as the compiler in Rust does.
#[test]
fn every_stage_is_the_same() {
    let out = std::env::temp_dir().join(format!("opc-selfhost-{}", std::process::id()));
    std::fs::create_dir_all(&out).unwrap();
    let own = out.join("opc");
    let built = opc().args(["build", "-o"]).arg(&own).arg("selfhost").output().unwrap();
    assert!(built.status.success(), "{}", text(&built));
    let mut wrong = Vec::new();
    for (file, tests) in [("examples/hello.op", false), ("tests/run/forever.op", true), ("tests/run/matching.op", true)] {
        let name = Path::new(file).file_stem().unwrap().to_str().unwrap();
        for (rust, opoka) in [(vec!["--mir"], vec!["--mir"]), (vec![], vec![]), (vec!["--llvm"], vec!["--llvm"]), (vec!["--release", "--llvm"], vec!["-O", "--llvm"]), (vec!["--release", "--target", "aarch64-linux"], vec!["-O", "--target", "aarch64-linux"])] {
            let what = if tests { &["--tests"][..] } else { &[] };
            let (options, more): (Vec<&str>, Vec<&str>) = rust.iter().partition(|o| !matches!(**o, "--mir" | "--llvm"));
            let a = opc().arg("emit").args(options).args(what).args(more).arg(file).output().unwrap();
            let b = Command::new(&own).current_dir(root()).arg("emit").args(what).args(&opoka).arg(format!("{name}={file}")).output().unwrap();
            assert!(a.status.success(), "{file} {rust:?}: {}", text(&a));
            if a.stdout != b.stdout {
                wrong.push(format!("{file} {opoka:?}: {}", String::from_utf8_lossy(&b.stderr)));
            }
        }
    }
    // What is wrong with a program, it says in the same words.
    let bad = out.join("bad.op");
    std::fs::write(&bad, "use std.io;\n\nfn main() effects [io] {\n    let x: u32 = \"a\";\n    io.println(f\"{y}\");\n}\n").unwrap();
    let b = Command::new(&own).current_dir(&out).args(["emit", "--check", "bad=bad.op"]).output().unwrap();
    let a = opc().current_dir(&out).args(["check", "bad.op"]).output().unwrap();
    let (a, b) = (text(&a), text(&b));
    assert!(b.contains("TYP-3") && b.contains("MOD-8"), "{b}");
    for line in b.lines() {
        assert!(a.contains(line), "only the compiler in Opoka says: {line}\n{a}");
    }
    let _ = std::fs::remove_dir_all(&out);
    assert!(wrong.is_empty(), "different:\n{}", wrong.join("\n"));
}
