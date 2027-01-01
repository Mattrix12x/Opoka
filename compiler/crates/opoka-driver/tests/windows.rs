//! Programs for Windows. Wine stands in for Windows where the tests do not run on it. What they write and how they end is what the same
//! programs do elsewhere.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").canonicalize().expect("the repository")
}

/// A program with few variables of the environment: Wine does not start with very many of them. It keeps its files between the tests.
fn plain(program: &str) -> Command {
    let mut c = Command::new(program);
    if !cfg!(windows) {
        c.env_clear().envs(std::env::vars_os().filter(|(k, _)| ["PATH", "HOME", "OPC_DLLS", "OPC_LLD", "OPC_CLANG"].iter().any(|n| k == n)));
        c.env("LANG", "C.UTF-8").env("WINEDEBUG", "-all").env("WINEPREFIX", Path::new(env!("CARGO_TARGET_TMPDIR")).join("wine"));
    }
    c.env("OPC_CACHE", "off").current_dir(root().join("tests"));
    c
}

/// Whether Windows or Wine, and what links for it, are here.
fn is_there() -> bool {
    static THERE: OnceLock<bool> = OnceLock::new();
    *THERE.get_or_init(|| {
        let has = |p: &str, a: &[&str]| plain(p).args(a).output().is_ok_and(|o| o.status.success());
        // The first program makes the files of Wine, and that takes a while.
        let there = (cfg!(windows) || has("wine", &["cmd", "/c", "exit"])) && has("lld-link", &["--version"]) && opoka_codegen_llvm::available().is_ok();
        if !there {
            println!("Windows is not tested: Wine, `clang` or `lld-link` is missing");
        }
        there
    })
}

fn said(mut c: Command) -> (i32, String) {
    let done = c.stdin(Stdio::null()).output().expect("it runs");
    (done.status.code().unwrap_or(-1), String::from_utf8_lossy(&[done.stdout, done.stderr].concat()).into_owned())
}
fn opc(args: &[&str]) -> (i32, String) {
    let mut c = plain("timeout");
    c.arg("500").arg(env!("CARGO_BIN_EXE_opc")).args(args);
    said(c)
}
fn run(program: &str, args: &[&str]) -> (i32, String) {
    let mut c = plain(if cfg!(windows) { program } else { "wine" });
    if !cfg!(windows) {
        c.arg(program);
    }
    c.args(args);
    said(c)
}

/// A directory for the files of one test.
struct Place(PathBuf);
impl Place {
    fn new(name: &str) -> Place {
        let dir = std::env::temp_dir().join(format!("opc-windows-{name}-{}", std::process::id()));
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
fn the_examples_do_what_they_do_elsewhere() {
    if !is_there() {
        return;
    }
    for name in ["hello.op", "words.op", "calculator.op", "primes.op", "kitchen.op", "library"] {
        let want = std::fs::read_to_string(root().join("examples").join(name).with_extension("out")).expect("there");
        for way in WAYS {
            let (status, text) = opc(&[&["run", "--target", "x86_64-windows"], way, &[&format!("../examples/{name}")]].concat());
            let want: String = want.lines().filter(|l| *l != "--- standard error").map(|l| format!("{l}\n")).collect();
            assert_eq!(format!("{text}--- status {status}\n"), want, "{way:?} {name}");
        }
    }
}

/// Every test of the language and of what the library asks the system for: files, threads, locks, tasks.
#[test]
fn the_tests_of_the_language_and_the_library_pass() {
    if !is_there() {
        return;
    }
    let mut files: Vec<PathBuf> = ["run", "hosted"].iter().flat_map(|d| std::fs::read_dir(root().join("tests").join(d)).expect("there").flatten()).map(|e| e.path()).collect();
    // These say themselves that they are not for Windows.
    files.retain(|p| p.extension().is_some_and(|e| e == "op") && !p.ends_with("run/rare.op"));
    files.sort();
    let wrong: Vec<String> = opoka_target::together(files, |_, file| {
        let file = file.to_str().expect("UTF-8");
        WAYS.iter().filter_map(|way| {
            let (status, text) = opc(&[&["test", "--target", "x86_64-windows"], *way, &[file]].concat());
            let is_right = status == 0 && text.ends_with(" passed, 0 failed\n") && !text.ends_with("\n0 passed, 0 failed\n");
            (!is_right).then(|| format!("{file} {way:?}: {status}\n{text}"))
        }).collect::<Vec<_>>()
    }).into_iter().flatten().collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Windows passes values in another way than other systems do.
#[test]
fn values_travel_to_c_and_back() {
    if !is_there() {
        return;
    }
    let place = Place::new("values");
    let want: String = ["one", "nested", "pair", "mixed", "large", "either", "whole", "wide", "three", "both", "point", "short", "not", "many", "calls", "c asks"].iter().map(|n| format!("{n}: right\n")).collect();
    for level in ["-O0", "-O2"] {
        let object = place.name("values.o");
        let c = Command::new("clang").args(["--target=x86_64-pc-windows-msvc", level, "-c", "-o", &object]).arg(root().join("tests/ffi/values/values.c")).output().expect("clang runs");
        assert!(c.status.success(), "{}", String::from_utf8_lossy(&c.stderr));
        for way in WAYS {
            let seen = opc(&[&["run", "--target", "x86_64-windows"], way, &["ffi/values/board.op", "ffi/values/values.op", &object]].concat());
            assert_eq!(seen, (0, want.clone()), "{level} {way:?}");
        }
    }
}

/// What a program gets from the one that starts it, and how it ends.
#[test]
fn programs_begin_and_end_as_elsewhere() {
    if !is_there() {
        return;
    }
    let place = Place::new("ends");
    let source = place.write("ends.op", "use std.env;\nuse std.io;\nuse std.process;\n\nfn deep(n: u64) effects [trap] -> u64 {\n    return n == 0 ? 0 : deep(n - 1) + n % 3;\n}\n\nfn main() effects [alloc, io, trap] {\n    for a in env.args().iter().skip(1) {\n        io.println(f\"<{a}>\");\n    }\n    let what: String = env.args().last().map(fn (a: &String) -> String {\n        return a.clone();\n    }) orelse return;\n    match what.as_str() {\n        \"seven\" => process.exit(7),\n        \"trap\" => trap(\"on purpose\"),\n        \"deep\" => io.println(f\"{deep(100_000_000)}\"),\n        _ => {\n        }\n    }\n}\n");
    let out = place.name("ends.exe");
    for way in WAYS {
        assert_eq!(opc(&[&["build", "--target", "x86_64-windows", "-o", &out], way, &[&source]].concat()), (0, String::new()));
        assert_eq!(run(&out, &["two words", "", "a \"quote\" \\", "żaba"]), (0, "<two words>\n<>\n<a \"quote\" \\>\n<żaba>\n".into()), "{way:?}");
        assert_eq!(run(&out, &["seven"]), (7, "<seven>\n".into()), "{way:?}");
        let (status, text) = run(&out, &["trap"]);
        assert!(status == 134 && text.starts_with("<trap>\ntrap: on purpose\n  at ends:"), "{way:?} {status} {text}");
    }
    // Two times the same bytes.
    let first = std::fs::read(&out).expect("made");
    opc(&["build", "--target", "x86_64-windows", "-o", &out, "--release", &source]);
    assert!(first == std::fs::read(&out).expect("made"));
}

/// A DLL in Opoka, and a program that uses it. What it does not have is said when the program is made.
#[test]
fn a_program_uses_a_library() {
    if !is_there() {
        return;
    }
    let place = Place::new("dll");
    let source = place.write("twice.op", "@export(\"twice\")\npub extern \"c\" fn twice(n: i32) effects [] -> i32 {\n    return n.wrapping_mul(2);\n}\n");
    let user = place.write("main.op", "use std.io;\n\nextern \"c\" {\n    fn twice(n: i32) effects [] -> i32;\n}\n\nfn main() effects [io, trap] {\n    unsafe(\"it only computes\") {\n        io.println(f\"{twice(21)}\");\n    }\n}\n");
    let out = place.name("main.exe");
    for way in WAYS {
        // Once beside the program, and once inside of it.
        for (kind, file) in [("--shared", "twice.dll"), ("--archive", "twice.lib")] {
            let library = place.name(file);
            assert_eq!(opc(&[&["build", kind, "--target", "x86_64-windows", "-o", &library], way, &[&source]].concat()), (0, String::new()));
            assert_eq!(opc(&[&["build", "--target", "x86_64-windows", "-o", &out], way, &[&user, &library]].concat()), (0, String::new()));
            if kind == "--archive" {
                std::fs::remove_file(place.name("twice.dll")).expect("there");
            }
            assert_eq!(run(&out, &[]), (0, "42\n".into()), "{way:?} {file}");
        }
    }
    let (status, text) = opc(&["build", "--target", "x86_64-windows", "-o", &out, &user]);
    assert!(status != 0 && text.contains("twice"), "{text}");
}

/// The package `page` with a window of its own, `web/page_windows`. The picture is drawn on a screen that nobody sees.
#[test]
fn a_program_has_a_window() {
    if !is_there() {
        return;
    }
    assert_eq!(opc(&["test", "--target", "x86_64-windows", "../web/page_windows"]), (0, "test page_windows.sound.a_voice_is_as_loud_as_in_a_browser ... ok\n1 passed, 0 failed\n".into()));
    for (package, count) in [("../web/solid", 12), ("../web/flat", 3), ("../web/tone", 10)] {
        let (status, text) = opc(&["test", "--release", "--target", "x86_64-windows", package]);
        assert!(status == 0 && text.ends_with(&format!("\n{count} passed, 0 failed\n")), "{text}");
    }
    let place = Place::new("window");
    let out = place.name("window.exe");
    let mut screen = None;
    if !cfg!(windows) {
        // It says which number it has got as soon as it is ready.
        let Ok(mut server) = Command::new("Xvfb").args(["-displayfd", "1", "-screen", "0", "800x600x24", "+extension", "GLX"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else {
            println!("the window is not tested: Xvfb is missing");
            return;
        };
        let mut number = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(server.stdout.take().expect("a pipe")), &mut number).expect("a number");
        screen = Some((server, format!(":{}", number.trim())));
    }
    let mut seen = Vec::new();
    for way in [&[][..], &["--release"]] {
        assert_eq!(opc(&[&["build", "--window", "--target", "x86_64-windows", "-o", &out], way, &["windows/window"]].concat()), (0, String::new()));
        let mut c = plain("timeout");
        c.arg("120");
        if let Some((_, name)) = &screen {
            // Wine keeps to the screen that its first program has, and the other tests have none.
            c.arg("wine").env("DISPLAY", name).env("WINEPREFIX", Path::new(env!("CARGO_TARGET_TMPDIR")).join("wine-with-a-screen"));
        }
        c.arg(&out);
        seen.push(said(c));
    }
    if let Some((mut server, _)) = screen {
        let _ = server.kill();
        let _ = server.wait();
    }
    for (status, text) in seen {
        // Wine tells about its own files, and the libraries for sound of a machine without sound about that.
        let lines: Vec<&str> = text.lines().filter(|l| !l.is_empty() && !l.starts_with("ALSA") && !l.starts_with("wine: ")).collect();
        assert_eq!((status, lines), (0, vec!["true true żaba true", "a picture of true, true, a window true", "typed 0, down false", "true closing"]));
    }
}

#[test]
fn what_does_not_fit_is_refused() {
    let place = Place::new("refused");
    let main = "fn main() {\n}\n";
    let strange = "extern \"c\" {\n    fn no_dll_has_this() effects [];\n}\n\nfn main() {\n    unsafe(\"nobody runs it\") {\n        no_dll_has_this();\n    }\n}\n";
    let mut cases: Vec<(&[&str], &str, &str)> = vec![
        (&["--target", "x86_64-windows", "--backend", "cranelift"], main, "Cranelift makes no code for x86_64-windows; LLVM does"),
        (&["--target", "x86_64-linux", "--window"], main, "`--window` is for programs for Windows; choose `--target x86_64-windows`"),
        (&["--target", "x86_64-windows", "--at", "4096"], main, "`--at`, `--stack` and `--script` say where a program without an operating system goes in memory"),
    ];
    if is_there() {
        cases.push((&["--target", "x86_64-windows"], strange, "no_dll_has_this"));
    }
    for (options, text, want) in cases {
        let file = place.write("p.op", text);
        let (status, said) = opc(&[&["build", "-o", &place.name("p.exe")], options, &[&file]].concat());
        assert!(status != 0 && said.contains(want), "{options:?} {text}\n{said}");
    }
}
