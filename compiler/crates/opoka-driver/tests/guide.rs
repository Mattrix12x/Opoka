//! `docs/GUIDE.md` teaches the language to those who have never seen it, so all of it has to be right.

use std::path::{Path, PathBuf};
use std::process::Command;

fn opc(args: &[&str], dir: &Path) -> (bool, String) {
    let done = Command::new(env!("CARGO_BIN_EXE_opc")).args(args).current_dir(dir).env("OPC_CACHE", "off").output().unwrap();
    (done.status.success(), String::from_utf8_lossy(&done.stdout).into_owned() + &String::from_utf8_lossy(&done.stderr))
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

#[test]
fn the_programs_of_the_guide_work() {
    let dir = std::env::temp_dir().join(format!("opoka-guide-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (fine, guide) = opc(&["guide"], &dir);
    assert!(fine && guide == std::fs::read_to_string(root().join("docs/GUIDE.md")).unwrap());
    let programs: Vec<&str> = guide.split("```opoka\n").skip(1).map(|p| p.split("```").next().unwrap()).collect();
    assert_eq!(programs.len(), 2);
    for (i, p) in programs.iter().enumerate() {
        let name = format!("guide{i}.op");
        std::fs::write(dir.join(&name), p).unwrap();
        for command in [&["check", &name][..], &["fmt", "--check", &name], &["test", &name]] {
            let (fine, said) = opc(command, &dir);
            assert!(fine, "{command:?}: {said}");
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The programs in `docs/THREADS.md`, in many orders and as machine code, and what it says there is.
#[test]
fn the_programs_about_threads_are_right() {
    let dir = std::env::temp_dir().join(format!("opc-threads-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let text = std::fs::read_to_string(root().join("docs/THREADS.md")).unwrap();
    assert_eq!(opc(&["guide", "threads"], &dir), (true, text.clone()));
    let programs: Vec<&str> = text.split("```opoka\n").skip(1).map(|p| p.split("```").next().unwrap()).collect();
    assert_eq!(programs.len(), 2);
    for p in programs {
        std::fs::write(dir.join("p.op"), p).unwrap();
        for command in [&["check", "p.op"][..], &["fmt", "--check", "p.op"], &["test", "p.op"], &["test", "--native", "p.op"], &["test", "--release", "p.op"]] {
            let (fine, said) = opc(command, &dir);
            assert!(fine, "{command:?}: {said}");
        }
    }
    let tests = ["hosted/locks.op", "hosted/threads.op", "hosted/channels.op", "hosted/tasks.op", "hosted/waits.op", "run/guide.op", "run/tasks.op", "run/atomics.op", "run/shared.op"];
    let used: String = tests.iter().map(|t| std::fs::read_to_string(root().join("tests").join(t)).unwrap()).collect();
    let section = text.split("\n## 4. ").nth(1).unwrap().split("\n## ").next().unwrap();
    let missing: Vec<String> = called(section).into_iter().filter(|n| !used.contains(&format!("{n}(")) && !used.contains(&format!("{n}["))).collect();
    assert!(missing.is_empty(), "{missing:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The names in front of a parenthesis in the code of a text.
fn called(text: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for code in text.split('`').skip(1).step_by(2) {
        for (at, _) in code.match_indices('(') {
            let start = code[..at].rfind(|c: char| !(c.is_alphanumeric() || c == '_')).map_or(0, |i| i + 1);
            names.push(code[start..at].to_string());
        }
    }
    names.retain(|n| !n.is_empty());
    names
}

/// The programs in `docs/TARGETS.md`: one without a system, and one that asks its processor.
#[test]
fn the_programs_about_targets_are_right() {
    let dir = std::env::temp_dir().join(format!("opc-targets-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let text = std::fs::read_to_string(root().join("docs/TARGETS.md")).unwrap();
    assert_eq!(opc(&["guide", "targets"], &dir), (true, text.clone()));
    let programs: Vec<&str> = text.split("```opoka\n").skip(1).map(|p| p.split("```").next().unwrap()).collect();
    for (p, targets) in programs.iter().zip([["aarch64-none", "x86_64-none"], ["x86_64-linux", "x86_64-none"]]) {
        std::fs::write(dir.join("p.op"), p).unwrap();
        for target in targets {
            let (fine, said) = opc(&["check", "--target", target, "p.op"], &dir);
            assert!(fine, "{target}: {said}\n{p}");
        }
        assert!(opc(&["fmt", "--check", "p.op"], &dir).0, "{p}");
    }
    assert_eq!(programs.len(), 2);
    // Every target is in its table, and every feature.
    for t in opoka_target::TARGETS.iter().filter(|t| t.has_code()) {
        assert!(text.contains(&format!("`{}`", t.name)), "{}", t.name);
    }
    for f in opoka_target::FEATURES {
        assert!(text.contains(&format!("`{}`", f.name)), "{}", f.name);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The programs in `docs/FFI.md`: one for zlib, one for the library of C, and a library.
#[test]
fn the_programs_about_foreign_code_are_right() {
    let dir = std::env::temp_dir().join(format!("opc-ffi-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let text = std::fs::read_to_string(root().join("docs/FFI.md")).unwrap();
    assert_eq!(opc(&["guide", "c"], &dir), (true, text.clone()));
    let blocks = |language: &str| -> Vec<&str> { text.split(&format!("```{language}\n")).skip(1).map(|p| p.split("```").next().unwrap()).collect() };
    let names = ["main.op", "sorted.op", "counter.op"];
    let programs = blocks("opoka");
    assert_eq!(programs.len(), names.len());
    for (name, p) in names.iter().zip(programs) {
        std::fs::write(dir.join(name), p).unwrap();
        assert!(opc(&["fmt", "--check", name], &dir).0, "{p}");
    }
    let (fine, said) = opc(&["bind", "zlib.h", "--effects", "alloc", "-o", "zlib.op"], &dir);
    if fine {
        assert_eq!(opc(&["run", "main.op", "zlib.op", "-l", "z"], &dir), (true, "60 bytes became 12\n".into()));
    } else {
        assert!(said.contains("file not found"), "{said}");
    }
    assert_eq!(opc(&["run", "--native", "sorted.op"], &dir), (true, "-7 .. 30, 0.50\nset: false\n".into()));
    let (fine, header) = opc(&["header", "counter.op"], &dir);
    let shown = blocks("c");
    assert!(fine && shown.len() == 2 && header.contains(shown[1]), "{header}");
    std::fs::write(dir.join("waits.h"), shown[0]).unwrap();
    let (fine, said) = opc(&["bind", "waits.h", "--effects", "none", "--inline", "waits.c"], &dir);
    assert!(fine && said.contains("pub fn wait_exited(status: c.Int) effects [] -> c.Int;"), "{said}");
    let (fine, said) = opc(&["build", "--archive", "--release", "-o", "libcounter.a", "counter.op"], &dir);
    assert!(fine, "{said}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// What the guide lists, these tests use.
#[test]
fn the_guide_names_only_what_there_is() {
    let guide = std::fs::read_to_string(root().join("docs/GUIDE.md")).unwrap();
    let tests = ["run/guide.op", "run/lists.op", "run/maps.op", "run/ordered.op", "run/shared.op", "run/words.op", "hosted/files.op", "run/mathematics.op",
        "run/numbers_at_random.op", "run/memory.op", "run/dates.op", "hosted/reports.op", "native/net.op", "packages/formats.op", "packages/encryption.op", "packages/characters.op",
        "packages/parsing.op", "run/boxes.op", "run/vectors.op", "run/parts.op"];
    let used: String = tests.iter().map(|t| std::fs::read_to_string(root().join("tests").join(t)).unwrap()).collect();
    let section = |n: u32| guide.split(&format!("\n## {n}. ")).nth(1).unwrap().split("\n## ").next().unwrap();
    let mut names = [called(section(3)), called(section(5))].concat();
    names.retain(|n| !["print", "println", "eprintln", "read_all", "read_text", "read_line", "exit", "f", "trap", "derive", "encoded"].contains(&n.as_str()));
    assert!(names.len() > 200, "{names:?}");
    let missing: Vec<&String> = names.iter().filter(|n| ![" ", "(", "."].iter().any(|b| used.contains(&format!("{b}{n}(")) || used.contains(&format!("{b}{n}[")))).collect();
    assert!(missing.is_empty(), "{missing:?}");
}
