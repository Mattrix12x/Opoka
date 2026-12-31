//! Code from elsewhere: values that travel between Opoka and C, for this machine and for others.

use opoka_link::{runner, Tools};
use opoka_target::{Target, TARGETS};
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// This machine, and the others whose programs it can link and run. These tests use a C library and types as Linux has them; Windows has
/// neither, and `windows.rs` compares what is passed to C there.
fn machines() -> Vec<&'static Target> {
    TARGETS.iter().filter(|t| t.hosted() && !t.is_windows()).filter(|t| {
        let there = Tools::of(t).and_then(|_| runner(t, Path::new("")));
        there.as_ref().err().iter().for_each(|e| println!("{t} is not tested: {e}"));
        **t == *Target::host() || there.is_ok()
    }).collect()
}

/// Runs a tool that compares Opoka with C, for each machine, with the same random numbers each time.
fn compare(tool: &str, count: &str) {
    for t in machines() {
        let mut c = Command::new("python3");
        c.arg(root().join("tests/tools").join(tool)).args(["--opc", env!("CARGO_BIN_EXE_opc"), "--seed", "8", "--rounds", "1", "--count", count]);
        if *t != *Target::host() {
            c.args(["--target", t.name]);
        }
        let out = c.output().expect("there is Python");
        assert!(out.status.success(), "{t}:\n{}{}", text(&out.stdout), text(&out.stderr));
    }
}

/// `tests/tools/abi.py` tries as many types and signatures as one wants.
#[test]
fn values_travel_like_in_c() {
    compare("abi.py", "24");
}

/// `tests/tools/headers.py` tries as many headers as one wants.
#[test]
fn random_headers_become_declarations() {
    compare("headers.py", "30");
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// A directory of a test's own.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("opc-foreign-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    dir
}

/// Runs `opc` with arguments and files: whether it went well, and what it wrote.
fn opc(args: &[&str], files: &[&Path]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_opc")).args(args).args(files).env("OPC_CACHE", "off").output().expect("it runs");
    (out.status.success(), text(&out.stdout), text(&out.stderr))
}

/// Machine code as it is from Cranelift, and the best of LLVM.
const WAYS: [&[&str]; 2] = [&["--native"], &["--release", "--backend", "llvm"]];

/// A library in C, the declarations that its header becomes, and a program that uses them.
#[test]
fn a_header_becomes_declarations() {
    let from = root().join("tests/ffi/bind");
    let (header, want, user) = (from.join("shapes.h"), from.join("shapes.op"), from.join("use_shapes.op"));
    let dir = scratch("bind");
    for t in machines() {
        let for_ = if *t == *Target::host() { vec![] } else { vec!["--target", t.name] };
        let (right, declared, said) = opc(&[&["bind"][..], &for_].concat(), &[&header]);
        assert!(right, "{t}: {said}");
        assert_eq!(declared, std::fs::read_to_string(&want).expect("the file is there"), "{t}: if this is better, write it to shapes.op");
        assert_eq!(
            said,
            "opc: left out, because their bodies are in the header, and no library has them; \
             `--inline FILE.c` writes functions for them: shape_double\n\
             opc: left out, because they are macros with parameters: SHAPES_JOIN, SHAPES_OF, SHAPES_MAX\n\
             opc: left out, because they take a `va_list`, which only C can make: shape_draw_v\n"
        );
        // Again, with functions for those whose bodies are in the header.
        let (more, inline) = (dir.join("shapes.op"), dir.join("inline.c"));
        let [declared, functions] = [&more, &inline].map(|p| p.to_str().expect("UTF-8"));
        let (right, _, said) = opc(&[&["bind", "-o", declared, "--inline", functions][..], &for_].concat(), &[&header]);
        assert!(right && !said.contains("shape_double") && said.contains("inline.c has 1 function; the program needs its object file"), "{t}: {said}");
        let [library, inline] = [&from.join("shapes.c"), &inline].map(|c| {
            let object = dir.join(c.file_name().expect("a file")).with_extension("o");
            let made = Tools::of(t).expect("a C compiler").command().args(["-O1", "-c", "-o"]).args([&object, c]).output().expect("it runs");
            assert!(made.status.success(), "{t}: {}", text(&made.stderr));
            object
        });
        for way in WAYS {
            let (right, done, said) = opc(&[&["test"][..], way, &for_].concat(), &[&user, &want, &library]);
            assert!(right && done.contains("4 passed, 0 failed"), "{t} {way:?}:\n{done}{said}");
            let (right, done, said) = opc(&[&["run"][..], way, &for_].concat(), &[&from.join("use_inline.op"), &more, &library, &inline]);
            assert!(right && done == "42 12.0 12.0\n", "{t} {way:?}:\n{done}{said}");
        }
    }
    // Only a part of it, with other effects.
    let (right, declared, said) = opc(&["bind", "--only", "shape_list,shape_done", "--effects", "alloc", "--effects", "shape_list_free=none"], &[&header]);
    assert!(right && said.is_empty() && !declared.contains("fn shape_area") && !declared.contains("SHAPES_"), "{said}{declared}");
    assert!(declared.contains("pub fn shape_list_new() effects [alloc] ->") && declared.contains("data: PtrMut[c.Void],\n    ) effects [];"), "{declared}");
    for (args, want) in [
        (&["bind", "-o", "x.op"][..], "`opc bind` needs a header"),
        (&["bind", "--effects", "fast"], "`fast` is no effect"),
        (&["bind", "--fast"], "`opc bind` has no option `--fast`"),
        (&["bind", "no/such/header.h"], "'no/such/header.h' file not found"),
    ] {
        let (right, _, said) = opc(args, &[]);
        assert!(!right && said.contains(want), "{args:?}: {said}");
    }
    let (right, _, said) = opc(&["bind", "--effects", "shape_circle=none"], &[&header]);
    assert!(!right && said.contains("no function has the name `shape_circle`"), "{said}");
    let _ = std::fs::remove_dir_all(dir);
}

/// The other way: a library in Opoka, the header that `opc header` makes of it, and a program in C and C++ that uses it.
#[test]
fn a_library_becomes_a_header() {
    let from = root().join("tests/ffi/header");
    let library = from.join("canvas.op");
    let dir = scratch("header");
    for t in machines() {
        let for_ = if *t == *Target::host() { vec![] } else { vec!["--target", t.name] };
        let (right, header, said) = opc(&[&["header"][..], &for_].concat(), &[&library]);
        assert!(right, "{t}: {said}");
        assert_eq!(header, std::fs::read_to_string(from.join("canvas.h")).expect("the file is there"), "{t}: if this is better, write it to canvas.h");
        for way in [&[][..], &["--release", "--backend", "llvm"]] {
            let libraries = [("--archive", dir.join("libcanvas.a")), ("--shared", dir.join("libcanvas.so"))];
            for (kind, out) in &libraries {
                let (right, _, said) = opc(&[&["build", kind, "-o", out.to_str().expect("UTF-8")][..], way, &for_].concat(), &[&library]);
                assert!(right, "{t}: {said}");
            }
            // C++ too, where its compiler is.
            for language in ["c", "c++"] {
                let (object, program) = (dir.join("main.o"), dir.join("program"));
                let cc = || Tools::of(t).expect("a C compiler").command();
                let made = cc().args(["-x", language, "-Wall", "-Wextra", "-Werror", "-c", "-o"]).arg(&object).arg(from.join("main.c")).output().expect("it runs");
                if language == "c++" && text(&made.stderr).contains("cc1plus") {
                    println!("{t} has no compiler for C++");
                    continue;
                }
                assert!(made.status.success(), "{t} {language}: {}", text(&made.stderr));
                for (kind, library) in &libraries {
                    let linked = cc().arg("-o").arg(&program).args([&object, library]).arg("-lm").output().expect("it runs");
                    assert!(linked.status.success(), "{t} {language}: {}", text(&linked.stderr));
                    let out = runner(t, &program).expect("it can be run").output().expect("it runs");
                    assert_eq!(text(&out.stdout), "3 shapes\n3 10 filled 1\n29 1065740 1 7\n", "{t} {language} {way:?} {kind}");
                }
            }
        }
    }
    let (right, _, said) = opc(&["header"], &[&root().join("tests/run/numbers.op")]);
    assert!(!right && said.contains("nothing is exported here"), "{said}");
    let _ = std::fs::remove_dir_all(dir);
}

/// A library of the system, and a program that uses it.
struct Library {
    headers: &'static [&'static str],
    /// What the program calls the module of its declarations.
    module: &'static str,
    how: &'static [&'static str],
    link: &'static str,
    program: &'static str,
    says: &'static str,
}

const LIBRARIES: [Library; 7] = [
    Library { headers: &["zlib.h"], module: "zlib", how: &["--effects", "alloc"], link: "z", program: "zlib/squeeze.op", says: "4090 bytes and the sum a33953fd\n" },
    Library {
        headers: &["sqlite3.h"],
        module: "sqlite3",
        how: &["--only", "sqlite3,SQLITE_", "--effects", "alloc,io", "--effects", "sqlite3_close,sqlite3_finalize=none"],
        link: "sqlite3",
        program: "sqlite/points.op",
        says: "13 bytes: trzy żółte 25.0\n4 bytes: zwei 15.0\n3 bytes: one 5.0\nerror 1: no such table: missing\n",
    },
    Library {
        headers: &["openssl/evp.h", "openssl/err.h"],
        module: "evp",
        how: &["--only", "EVP_,ERR_"],
        link: "crypto",
        program: "openssl/digest.op",
        says: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n",
    },
    Library { headers: &["pcre2.h"], module: "pcre2", how: &["-DPCRE2_CODE_UNIT_WIDTH=8"], link: "pcre2-8", program: "pcre2/words.op", says: "In n\nWarsaw arsaw\nKraków raków\n" },
    Library {
        headers: &["glib.h"],
        module: "glib",
        how: &["-I/usr/include/glib-2.0", "-I/usr/lib/x86_64-linux-gnu/glib-2.0/include", "-I/usr/lib64/glib-2.0/include", "--only", "g_hash_table,g_str,g_free,g_error_free,g_file_get_contents,GError"],
        link: "glib-2.0",
        program: "glib/table.op",
        says: "3 words, 14 letters\n0 Failed to open file “/no/such/file”: No such file or directory\n",
    },
    Library { headers: &["cairo/cairo.h"], module: "cairo", how: &[], link: "cairo", program: "cairo/circle.op", says: "ff1966cc 0\n64 x 48\n" },
    Library { headers: &["expat.h"], module: "expat", how: &[], link: "expat", program: "expat/elements.op", says: "a x=1 y=zwei\n b\n c\n  d z=3\n" },
];

/// Libraries of the system, through what `opc bind` says about their headers, if this system has them.
#[test]
fn libraries_of_the_system() {
    let dir = scratch("system");
    for l in LIBRARIES {
        let declared = dir.join(format!("{}.op", l.module));
        let (right, _, said) = opc(&[&["bind", "-o", declared.to_str().expect("UTF-8")][..], l.headers, l.how].concat(), &[]);
        if !right && said.contains("file not found") {
            println!("{} is not tested: this system has no {}", l.program, l.headers[0]);
            continue;
        }
        assert!(right, "{said}");
        let program = root().join("tests/ffi").join(l.program);
        for way in WAYS {
            let (right, done, said) = opc(&[&["run"][..], way, &["-l", l.link]].concat(), &[&program, &declared]);
            assert!(right && done == l.says, "{} {way:?}: {done}{said}", l.program);
        }
        // Without the library.
        let (right, _, said) = opc(&["run", "--native"], &[&program, &declared]);
        assert!(!right && said.contains("nothing that is linked has `") && said.contains("`-l NAME` links a library of the system"), "{said}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// A library that the program opens itself, and a function in it.
#[test]
fn a_library_opened_while_the_program_runs() {
    let program = root().join("tests/ffi/zlib/opened.op");
    for way in WAYS {
        let (right, done, said) = opc(&[&["run"][..], way].concat(), &[&program]);
        assert!(right && ["cbf43926 true\n", "there is no zlib\n"].contains(&done.as_str()), "{way:?}: {done}{said}");
    }
}

/// Runs a program and gives what it wrote. `None` says that the program is not on this machine.
fn run(c: &mut Command) -> Option<(bool, String, String)> {
    let out = c.output().ok()?;
    Some((out.status.success(), text(&out.stdout), text(&out.stderr)))
}

/// A library in C++: through functions with the C ABI, and through the symbols of its own functions.
#[test]
fn a_library_in_cpp() {
    let (from, dir) = (root().join("tests/ffi/cpp"), scratch("cpp"));
    let object = dir.join("words.o");
    let Some((right, _, said)) = run(Command::new("g++").args(["-O1", "-Wall", "-Werror", "-c", "-o"]).arg(&object).arg(from.join("words.cpp"))) else {
        println!("this machine has no g++");
        return;
    };
    assert!(right, "{said}");
    for way in WAYS {
        let (right, done, said) = opc(&[&["run"][..], way, &["-l", "stdc++"]].concat(), &[&from.join("main.op"), &object]);
        assert!(right && done == "3 2 1..3 2.0 1\n0 stol 0 42\n", "{way:?}: {done}{said}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// A library in Rust for a program in Opoka, and a library in Opoka for a program in Rust.
#[test]
fn rust_and_opoka_call_each_other() {
    let (from, dir) = (root().join("tests/ffi/rust"), scratch("rust"));
    let library = dir.join("libsums.a");
    let rustc = || {
        let mut c = Command::new("rustc");
        c.args(["--edition", "2024", "-O"]);
        c
    };
    let made = run(rustc().args(["--crate-type", "staticlib", "-o"]).arg(&library).arg(from.join("sums.rs"))).expect("there is a compiler for Rust");
    assert!(made.0, "{}", made.2);
    for way in WAYS {
        // Rust's own library needs this one.
        let (right, done, said) = opc(&[&["run"][..], way, &["-l", "gcc_s"]].concat(), &[&from.join("main.op"), &library]);
        assert!(right && done == "Stats(count: 4, mean: 3.0, largest: 12) 385\nKind.even Kind.odd\napple=1 pear=2 \n", "{way:?}: {done}{said}");
    }
    let (archive, program) = (dir.join("libcanvas.a"), dir.join("user"));
    for way in [&[][..], &["--release", "--backend", "llvm"]] {
        let (right, _, said) = opc(&[&["build", "--archive", "-o", archive.to_str().expect("UTF-8")][..], way].concat(), &[&root().join("tests/ffi/header/canvas.op")]);
        assert!(right, "{said}");
        let made = run(rustc().arg("-o").arg(&program).arg(from.join("user.rs")).arg("-L").arg(&dir).args(["-l", "static=canvas", "-l", "m"])).expect("it runs");
        assert!(made.0, "{}", made.2);
        let (right, done, said) = run(&mut Command::new(&program)).expect("it runs");
        assert!(right && done == "3 shapes, 27\n", "{done}{said}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// A module for Python, whose tables are data of the program.
#[test]
fn a_module_for_python() {
    let dir = scratch("python");
    let ask = "import sysconfig, os; p = sysconfig.get_paths()['include']; print(p if os.path.exists(p + '/Python.h') else '')";
    let include = run(Command::new("python3").args(["-c", ask])).map(|x| x.1.trim().to_string()).unwrap_or_default();
    if include.is_empty() {
        println!("this machine has no header of Python");
        return;
    }
    let declared = dir.join("python.op");
    let (right, _, said) = opc(&["bind", "-I", &include, "Python.h", "--only", "Py,PY,METH", "-o", declared.to_str().expect("UTF-8")], &[]);
    assert!(right, "{said}");
    for way in [&[][..], &["--release", "--backend", "llvm"]] {
        let module = dir.join("opmath.so");
        let (right, _, said) = opc(&[&["build", "--shared", "-o", module.to_str().expect("UTF-8")][..], way].concat(), &[&root().join("tests/ffi/python/opmath.op"), &declared]);
        assert!(right, "{said}");
        let user = "import opmath\nprint(opmath.gcd(84, -36), opmath.total([1, 2.5, 3]), opmath.gcd.__doc__, opmath.__doc__)\ntry: opmath.total([1, 'x'])\nexcept TypeError as e: print(e)";
        let (right, done, said) = run(Command::new("python3").args(["-c", user]).current_dir(&dir)).expect("it runs");
        assert!(right && done == "12 6.5 The greatest common divisor. Numbers, calculated in Opoka.\nmust be real number, not str\n", "{done}{said}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// LLVM optimises code in Opoka and in C together, and nothing is left of the call between them.
#[test]
fn optimised_together_with_c() {
    let (from, dir) = (root().join("tests/ffi/lto"), scratch("lto"));
    let (right, ir, said) = opc(&["emit", "--release", "--llvm", "--object"], &[&from.join("mix.op")]);
    assert!(right, "{said}");
    let (file, program) = (dir.join("mix.ll"), dir.join("program"));
    std::fs::write(&file, ir).expect("a file");
    let made = run(Command::new("clang").args(["-w", "-O2", "-flto", "-fuse-ld=lld", "-o"]).arg(&program).arg(from.join("main.c")).arg(&file));
    if !made.as_ref().is_some_and(|m| m.0) {
        println!("this machine has no Clang and LLD of one version: {}", made.map_or(String::new(), |m| m.2));
        return;
    }
    assert_eq!(run(&mut Command::new(&program)).expect("it runs").1, "c2451a399b72a3f4\n");
    if let Some((true, code, _)) = run(Command::new("objdump").arg("-d").arg(&program)) {
        assert!(!code.lines().any(|l| l.contains("call") && l.contains("<mix>")), "there is a call");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Shared libraries that are not the system's: the linker finds them, and so does the program when it starts.
#[test]
fn libraries_in_other_places() {
    let dir = scratch("places");
    let write = |name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::write(&path, text).expect("a file");
        path
    };
    let library = write("tripled.op", "@export(\"tripled\")\npub extern \"c\" fn tripled(x: i32) effects [] -> i32 {\n    return x.wrapping_mul(3);\n}\n");
    let program = write(
        "main.op",
        "use std.io;\n\nextern \"c\" {\n    fn tripled(x: i32) effects [] -> i32;\n}\n\nfn main() effects [io, trap] {\n    unsafe(\"it only calculates\") {\n        io.println(f\"{tripled(14)}\");\n    }\n}\n",
    );
    let shared = dir.join("libtripled.so.1");
    let (right, _, said) = opc(&["build", "--shared", "-o", shared.to_str().expect("UTF-8")], &[&library]);
    assert!(right, "{said}");
    // By its path, whatever its version is.
    let (right, done, said) = opc(&["run"], &[&program, &shared]);
    assert!(right && done == "42\n", "{done}{said}");
    // By its name, in a place of its own.
    std::fs::rename(&shared, dir.join("libtripled.so")).expect("a new name");
    let place = dir.to_str().expect("UTF-8");
    for args in [vec!["run", "-L", place, "-l", "tripled"], vec!["run", "-ltripled", &format!("-L{place}")]] {
        let (right, done, said) = opc(&args, &[&program]);
        assert!(right && done == "42\n", "{args:?}: {done}{said}");
    }
    let (right, _, said) = opc(&["run", "-l", "tripled"], &[&program]);
    assert!(!right && said.contains("tripled"), "{said}");
    let alone = write("alone.op", "@entry\nfn start() effects [] -> never {\n    loop {\n    }\n}\n\n@trap_handler\nfn stop(report: &core.trap.TrapReport) effects [io] -> never {\n    loop {\n    }\n}\n");
    for (args, file, want) in [
        (&["build", "--object", "-l", "z"][..], &library, "an object file has no libraries in it"),
        (&["build", "--archive", "-l", "z"], &library, "a library has no other libraries in it"),
        (&["build", "--target", "aarch64-none", "-l", "z"], &alone, "there is no library of the system on aarch64-none"),
    ] {
        let out = dir.join("out");
        let (right, _, said) = opc(&[args, &["-o", out.to_str().expect("UTF-8")]].concat(), &[file]);
        assert!(!right && said.contains(want), "{args:?}: {said}");
    }
    let _ = std::fs::remove_dir_all(dir);
}
