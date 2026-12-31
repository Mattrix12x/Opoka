//! `opc`, the command-line driver. It calls the other crates and holds no compiler logic itself.

mod docs;
mod foreign;
mod make;
mod packages;
mod sarif;
mod system;
mod trials;

use opoka_codegen_llvm::Cpu;
use opoka_diag::{explain, render, Diagnostic, Lines};
use opoka_interp::{Outcome, Stop};
use opoka_opt::prove::Proof;
use opoka_package::Wanted;
use opoka_protocol::workspace::EditError;
use opoka_protocol::{Workspace, CHECKED, UNCHECKED};
use opoka_query::Store;
use opoka_target::{Build, Target, TARGETS};
use packages::here;
use make::{compile, finish, how, How, improve, is_lir, Kept, read_lir, translate, valid_lir, Make, Output, NO_MAIN};
use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;
use system::System;

/// A compiler makes and drops millions of small things, on several threads at once.
#[cfg(unix)]
#[global_allocator]
static MEMORY: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// The language's name. It is written only here and in documentation (TD-048).
const LANGUAGE: &str = "Opoka";

const USAGE: &str = "usage: opc COMMAND

A package is a directory with an `opoka.toml`. Commands that take files work on the package that the current
directory is in if no file is named.

commands:
  new [--library] DIRECTORY         make a package with a first program, or a library with a first function
  add NAME --path DIRECTORY         use a package in another directory
  add NAME --git URL [--version V]  use a package from a Git repository: the version with the tag `vV`, or the
                                    latest one
  remove NAME                       do not use a package any more
  update [NAME...]                  use later versions that fit, of all packages or of some
  fetch [--accept NAME]...          get what the manifest asks for, and write `opoka.lock`. Nothing else uses the
                                    network. A new version that may do more than the last is taken only if it is named
  tree [--json]                     show which packages use which
  audit [--json]                    list what packages can do that the compiler does not check, with the places
  check [--json [--explain] | --sarif | --text] [--all-targets] FILE...
                                    report every problem in the files; exit 1 if there is any. --json is for tools
                                    and agents; with --explain, each problem comes with its rule and with what the
                                    place uses. --sarif is what code hosts read, --text is short
  run [--native] FILE... [-- WORD...]
                                    check the files and run `main`: in the interpreter, or as machine code. The
                                    words after `--` are the arguments of the program
  test [--native] [--only TEXT]... [--list] [--json] [--show] [--jobs N] [--timeout SECONDS] FILE...
                                    check the files and run their tests, several at a time: in the interpreter, or
                                    as machine code. --only chooses those with a text in their name. What a test
                                    writes is shown if it fails, or with --show. One that takes longer than 60
                                    seconds, or than --timeout, fails
  bench [--only TEXT]... [--list] [--json] [--samples N] [--micros N] [--save OUT] [--against FILE] FILE...
                                    run the functions marked `@bench`, optimised, and say how long what they measure
                                    takes. --against compares with what --save has kept, and says what is faster or
                                    slower and what only chance. Each has 30 samples of 5000 microseconds
  build [-o OUT] FILE...            check the files and make an executable of the one with `main`
  build --object | --shared | --archive [-o OUT] FILE...
                                    make an object file, a shared library or a static one with the functions
                                    that the files export
  emit [--mir | --llvm | --test-facts] [--tests | --object] FILE...
                                    print the program, its tests or its exports as LIR, as graphs (MIR), or
                                    as what LLVM gets; with --test-facts, as LIR that tests the facts it
                                    states while it runs
  bind [-o OUT] [--only START[,START...]] [--effects [FUNCTION[,FUNCTION...]=]NAME[,NAME...]]... [--inline OUT.c]
                                    HEADER...
                                    print the declarations of a C header for Opoka: of all names in it, or of
                                    those that start so. Its functions have the effects `[alloc, block, io,
                                    trap]`, or those that are given for all or for some; `none` is a name
                                    too. With --inline, functions whose bodies are in the header get others in C
                                    that a linker finds. Clang reads the header, and takes `-I` and `-D`
  header [-o OUT] FILE...           print a header for C and C++ with the functions that the files export
  rules [--record OUT] [FILE...]    prove rewrite rules for the optimiser with the solver Z3, or show for
                                    which numbers they are wrong; without a file, the compiler's own rules
  doc [--library] [-o DIRECTORY] [--json | --text] FILE...
                                    describe what others can use of the modules, from their declarations and the
                                    comments above them: as pages, in `build/doc` of a package, or as data or text
                                    for tools and agents; with --library, of the library
  doc --test FILE...                check and run the examples in the comments: what stands between ```opoka and ```
  fix [--dry-run] FILE...           apply every fix that is certain, then report what is left
  lint [--fix] [--json | --sarif | --text] [--strict] [--off | --warning | --error LINT]... FILE...
                                    report what is allowed and most likely not meant (docs/LINTS.md); exit 1 for
                                    lints that a manifest or `--error` makes errors, or with --strict for any.
                                    With --fix, apply the fixes that are certain first
  lint --list                       list the lints, with the levels they have if nobody says anything else
  fmt FILE...                       print each file in canonical form (chapter 03 §9)
  fmt --check FILE...               list the files that are not in canonical form; exit 1 if any
  fmt --write FILE...               rewrite the files that are not in canonical form
  edit [--dry-run] FILE...          read edits (REP-18) from standard input and apply them, all or none
  next FILE                         say what may come next after an unfinished program
  expand FILE                       print the implementations that `@derive` writes (CMP-8)
  explain CODE                      explain a diagnostic code, such as SYN-20
  guide [threads | c | targets | tools | library | MODULE]
                                    print a guide to the language, enough to write programs with; or how to use
                                    threads and tasks, or libraries in C, or how to work for other machines, or
                                    about packages, tests, measurements and editors; or
                                    the modules of the library, or what one of them has, such as `core.math`
  call METHOD [PARAMS] [FILE...]    call a protocol method (chapter 14) on the files; PARAMS is JSON
  serve                             serve the protocol on standard input and output
  lsp                               the language server for editors, on standard input and output
  tokens FILE                       print the tokens of a file, one per line
  targets                           list the machines that programs can be made for
  clean                             forget what earlier runs have kept
  version                           print the version

`check`, `build`, `run` and `emit` also take one .lir file: a program in the low-level representation.

`run` and `test` take these for programs with threads in the interpreter, which finds data races:
  --order N                         run in the order with this number. The same number gives the same order
                                    again; without it, each thread runs for a while, which is order 0
  --orders N                        only `test`: how many orders each test with threads is tried in, if they do
                                    not take too long; 25 if nothing is said

`check`, `lint`, `build`, `run`, `test`, `emit` and `fix` take these options too:
  --with NAME[,NAME...]             turn on features of the package
  --plain                           without those that are on by themselves
  --target NAME                     for another machine than this one, such as `aarch64-linux`. An emulator
                                    runs what is made for it: QEMU, or what OPC_RUNNER names
  --features NAME[,NAME...]         for processors that have more than every one of their kind, such as `avx2`
  --cpu NAME                        for a processor that Clang knows by this name, such as `x86-64-v3`,
                                    `neoverse-n1`, or `native` for the one of this machine

`build`, `run`, `test` and `emit` take these options too:
  --release                         optimise the program; `run` and `test` then use machine code
  --times                           say how long each part of a build takes
  --debug                           keep every variable in memory, where a debugger such as GDB finds it. Functions
                                    and lines are known to debuggers always
  --backend llvm | cranelift        what makes machine code: with --release, LLVM if there is a `clang`,
                                    which makes faster code, otherwise Cranelift, which is there sooner
  --decisions FILE                  write down what the optimiser has decided, as a policy
  --policy FILE                     take decisions from such a file, where they differ from the usual ones
  --rules FILE                      use more rewrite rules; each has to be proved first
  --profile FILE                    use the counts that a program made with --profile-to has written
  --profile-to FILE                 make a program that counts how often its parts run, and writes that to
                                    FILE when `main` returns
  --without PASS[,PASS...]          leave out passes of the optimiser

`build` and `run` take these for a program without an operating system, such as with `--target aarch64-none`:
  --at ADDRESS                      where in memory it starts, such as `0x80000`
  --stack BYTES                     how large its stack is; 65536 if nothing is said
  --script FILE                     a linker script that says what lies where, instead of a simple one

Files that end with .o, .a, .so or .s become part of what is built: object files, libraries and assembly. These take
libraries of the system by their names, and then make machine code too:
  -l NAME                           link a library, such as `-l z` for `libz.so` or `libz.a`
  -L DIRECTORY                      look for libraries there first

A file is a module named after it: src/geometry.op is `geometry`. NAME=FILE gives it another name. A
directory is a package named after it, with every module in its src/: web/src/net/tcp.op is
`web.net.tcp`, and web/src/main.op or web/src/lib.op is `web`.

Packages from elsewhere are kept with the user's data, or in the directory that OPC_PACKAGES names.
Results are kept in the user's cache directory, or in the one that OPC_CACHE names. OPC_CACHE=off keeps
nothing. OPC_SOLVER names the solver, if it is not `z3`, OPC_CLANG the compiler for LLVM IR, if it is not
`clang`, and OPC_CC the C compiler that assembles and links.";

/// Writes to the standard output. Who reads it may stop early, as `head` does, and then nothing is left to
/// do. The status is that of a program which the system stops for this.
fn say(text: String) {
    if std::io::stdout().lock().write_all(text.as_bytes()).is_err() {
        std::process::exit(141);
    }
}
macro_rules! print {
    ($($part:tt)*) => { say(format!($($part)*)) };
}
macro_rules! println {
    ($($part:tt)*) => { say(format!($($part)*) + "\n") };
}

/// The same for everything that is written with `println!`, which panics then.
fn stop_quietly() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if info.payload().downcast_ref::<String>().is_some_and(|s| s.starts_with("failed printing to stdout")) {
            std::process::exit(141);
        }
        usual(info);
        eprintln!("opc: this is a mistake in the compiler, whatever the program is. Please report it with the program; a change near the last thing that was written may avoid it");
    }));
}

fn main() -> ExitCode {
    stop_quietly();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or_default();
    let done = match args.first().map(String::as_str) {
        Some("new") if !rest.is_empty() => packages::new(rest),
        Some("add") if !rest.is_empty() => packages::add(rest),
        Some("remove") if !rest.is_empty() => packages::remove(rest),
        Some("update") => packages::update(rest),
        Some("fetch") => packages::fetch(rest),
        Some("tree") => packages::tree(rest),
        Some("audit") => packages::audit(rest),
        Some("check") => check(rest),
        Some("run") => return run(rest),
        Some("test") => trials::test(rest),
        Some("bench") => trials::bench(rest),
        Some("build") => build(rest),
        Some("emit") => emit(rest),
        Some("bind") if !rest.is_empty() => foreign::bind(rest),
        Some("header") if !rest.is_empty() => foreign::header(rest),
        Some("rules") => rules(rest),
        Some("fix") => fix(rest),
        Some("lint") => lint(rest),
        Some("lsp") if rest.is_empty() => lsp(),
        Some("doc") => docs::doc(rest),
        Some("fmt") => fmt(rest),
        Some("edit") if !rest.is_empty() => edit(rest),
        Some("next") if rest.len() == 1 => next(&rest[0]),
        Some("expand") if rest.len() == 1 => expand(&rest[0]),
        Some("explain") if rest.len() == 1 => explain_code(&rest[0]),
        Some("guide") if rest.len() < 2 => guide(rest.first().map_or("language", String::as_str)),
        Some("call") if !rest.is_empty() => call(rest),
        Some("serve") if rest.is_empty() => {
            opoka_protocol::serve(std::io::stdin().lock(), std::io::stdout().lock(), store()).map(|()| true).map_err(|e| e.to_string())
        }
        Some("tokens") if rest.len() == 1 => tokens(&rest[0]),
        Some("targets") if rest.is_empty() => {
            targets();
            Ok(true)
        }
        Some("clean") if rest.is_empty() => clean(),
        Some("version" | "--version" | "-V") if rest.is_empty() => {
            println!("opc {} for {LANGUAGE} {}", env!("CARGO_PKG_VERSION"), opoka_tree::LANGUAGE_VERSION);
            Ok(true)
        }
        Some("--help" | "-h" | "help") => {
            match rest.first() {
                Some(c) if !usage_of(c).is_empty() => print!("{}", usage_of(c)),
                _ => println!("{USAGE}"),
            }
            Ok(true)
        }
        Some(c) if !usage_of(c).is_empty() => Err(format!("`{c}` is used like this:\n{}", usage_of(c).trim_end())),
        Some(c) => {
            let near = commands().into_iter().map(|x| (opoka_syntax::undefined::distance(c, x), x)).filter(|x| x.0 <= 2 && x.0 < x.1.len()).min();
            Err(format!("there is no command `{c}`; {}`opc help` shows them all", near.map_or(String::new(), |x| format!("`{}` is one, and ", x.1))))
        }
        None => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("opc: {e}");
            ExitCode::from(2)
        }
    }
}

/// The names of the commands, as the usage has them.
fn commands() -> Vec<&'static str> {
    let mut all: Vec<&str> = USAGE.lines().filter_map(|l| l.strip_prefix("  ")?.split(' ').next()).filter(|w| w.starts_with(|c: char| c.is_ascii_lowercase())).collect();
    all.dedup();
    all
}
/// What the usage says about a command.
fn usage_of(command: &str) -> String {
    let mut inside = false;
    USAGE.lines().take_while(|l| !l.starts_with("options")).filter(|l| {
        if let Some(l) = l.strip_prefix("  ").filter(|l| !l.starts_with(' ')) {
            inside = l.split(' ').next() == Some(command);
        } else if !l.starts_with(' ') {
            inside = false;
        }
        inside
    }).map(|l| format!("{l}\n")).collect()
}

/// Whether the command found nothing wrong, or why it could not run.
type Done = Result<bool, String>;

fn read(path: &str) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    String::from_utf8(bytes).map_err(|e| format!("{path} is not UTF-8 at byte {} (LEX-1)", e.utf8_error().valid_up_to()))
}

fn write(path: &str, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| format!("cannot write {path}: {e}"))
}

/// What earlier runs have found, if this user keeps it.
fn store() -> Option<Store> {
    let root = Store::place()?;
    Store::tidy(&root);
    Some(Store::open(&root))
}

/// `opc guide`: prints what one has to know about a topic.
fn guide(topic: &str) -> Done {
    say(opoka_protocol::guide(topic).ok_or_else(|| opoka_protocol::no_guide(topic))?);
    Ok(true)
}

/// Prints the machines that programs can be made for.
fn targets() {
    for t in TARGETS {
        let host = if *t == *Target::host() { ", which is this machine" } else { "" };
        let what = match (t.has_code(), t.hosted()) {
            (false, _) => "programs are checked and interpreted",
            (_, true) => "machine code, for programs that use the system",
            _ if t.is_guest() => "WebAssembly, for pages in a browser and other hosts",
            _ if t.kernel => "machine code, for a kernel: without floats and vectors",
            _ => "machine code, for programs without an operating system",
        };
        println!("{:16} {what}{host}", t.name);
    }
}

/// What a program is for, if the arguments say it, and one processor if they name it. And which features of the
/// package are on.
struct Machine {
    build: Option<Build>,
    cpu: Option<Cpu>,
    wanted: Wanted,
}

/// Takes that out of the arguments.
fn machine(args: &[String]) -> Result<(Machine, Vec<String>), String> {
    let (mut build, mut said, mut features, mut cpu, mut rest) = (Build::default(), false, Vec::new(), None, Vec::new());
    let mut wanted = Wanted::default();
    let mut args = args.iter();
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("`{a}` needs a value"));
        match a.as_str() {
            "--target" => {
                let name = value()?;
                said = true;
                build.target = Target::named(name).ok_or_else(|| format!("there is no target `{name}`; there are {}", TARGETS.iter().map(|t| t.name).collect::<Vec<_>>().join(", ")))?;
            }
            "--features" => features.extend(value()?.split(',')),
            "--cpu" => cpu = Some(value()?),
            "--with" => wanted.features.extend(value()?.split(',').map(str::to_string)),
            "--plain" => wanted.plain = true,
            _ => rest.push(a.clone()),
        }
    }
    said |= !features.is_empty();
    for f in features {
        build.features.add(build.target, f)?;
    }
    let cpu = cpu.map(|name| opoka_codegen_llvm::cpu(build.target, name)).transpose()?;
    if let Some(c) = &cpu {
        said = true;
        build.features.extend(&c.features);
    }
    Ok((Machine { build: said.then_some(build), cpu, wanted }, rest))
}

/// Opens files as modules for a machine, or a package with all that it needs. Returns each module with its file.
fn open(files: &[String], build: &Build, wanted: &Wanted) -> Result<(Workspace, Vec<(String, String)>), String> {
    let mut ws = Workspace { build: build.clone(), store: store(), ..Workspace::default() };
    if let Some(dir) = files.iter().find(|f| packages::is_package(f)) {
        if files.len() > 1 {
            return Err(format!("{dir} is a package, which is opened alone: its manifest says what else it needs"));
        }
        let own = packages::open(&mut ws, dir, wanted)?;
        return Ok((ws, own));
    }
    if !wanted.features.is_empty() || wanted.plain {
        return Err("`--with` and `--plain` choose features of a package, and these files are none".into());
    }
    let mut names: Vec<(String, String)> = Vec::new();
    let mut all: Vec<(String, String)> = Vec::new();
    for arg in files {
        match arg.split_once('=') {
            Some((name, path)) => all.push((name.to_string(), path.to_string())),
            None if Path::new(arg).is_dir() => all.extend(package(arg)?),
            None => {
                let stem = Path::new(arg).file_stem().and_then(|s| s.to_str()).unwrap_or(arg);
                all.push((stem.to_string(), arg.clone()));
            }
        }
    }
    let mut texts = Vec::new();
    for (name, path) in all {
        if let Some((_, other)) = names.iter().find(|(n, _)| *n == name) {
            return Err(format!("{other} and {path} would both be the module `{name}`; name one with NAME=FILE"));
        }
        texts.push((name.clone(), read(&path)?));
        ws.files.insert(name.clone(), path.clone());
        names.push((name, path));
    }
    ws.open_all(texts);
    Ok((ws, names))
}

/// The modules of a package: every file in its `src/`, by the path that MOD-4 gives it.
fn package(dir: &str) -> Result<Vec<(String, String)>, String> {
    let full = std::fs::canonicalize(dir).map_err(|e| format!("cannot read {dir}: {e}"))?;
    let name = full.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
    let mut out = Vec::new();
    let mut open = vec![(Path::new(dir).join("src"), name.clone())];
    while let Some((folder, path)) = open.pop() {
        let entries = std::fs::read_dir(&folder).map_err(|e| format!("cannot read {}: {e}", folder.display()))?;
        for entry in entries.flatten() {
            let file = entry.path();
            let Some(stem) = file.file_stem().and_then(|s| s.to_str()) else { continue };
            let root = path == name && matches!(stem, "main" | "lib");
            let module = if root { name.clone() } else { format!("{path}.{stem}") };
            if file.is_dir() {
                open.push((file, module));
            } else if file.extension().is_some_and(|e| e == "op") {
                let plain = |s: &str| s.starts_with(|c: char| c.is_ascii_lowercase()) && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
                if let Some(bad) = module.split('.').find(|s| !plain(s)) {
                    return Err(format!("{} would be the module `{module}`, and `{bad}` is not in lower_snake_case (SYN-46)", file.display()));
                }
                out.push((module, file.to_string_lossy().into_owned()));
            }
        }
    }
    if out.is_empty() {
        return Err(format!("{dir}/src has no file that ends in .op"));
    }
    out.sort();
    Ok(out)
}

fn check(args: &[String]) -> Done {
    let (Machine { build, wanted, .. }, args) = machine(args)?;
    let (all, args): (Vec<String>, Vec<String>) = args.into_iter().partition(|a| a == "--all-targets");
    let (forms, files): (Vec<String>, Vec<String>) = args.iter().cloned().partition(|a| matches!(a.as_str(), "--json" | "--text" | "--sarif" | "--explain"));
    let form = form_of(&forms)?;
    let files = &here("check", files.to_vec())?[..];
    if !all.is_empty() {
        // What a build leaves out for one machine is checked for another (CMP-7).
        let targets = packages::manifest_of(&files[0])?.targets;
        if build.is_some() || targets.is_empty() {
            return Err("`--all-targets` checks for each machine that the manifest lists under `targets` in `[build]`".into());
        }
        let mut good = true;
        for t in targets {
            println!("for {t}:");
            good &= check(&[vec!["--target".into(), t], if wanted.plain { vec!["--plain".into()] } else { Vec::new() }, wanted.features.iter().flat_map(|f| ["--with".into(), f.clone()]).collect(), args.clone()].concat())?;
        }
        return Ok(good);
    }
    if let Some(path) = is_lir(files) {
        return match read_lir(path, build.as_ref())? {
            Ok(_) => {
                println!("0 problems in {path} (checked: LIR)");
                Ok(true)
            }
            Err(problems) => {
                problems.iter().for_each(|p| println!("{p}"));
                println!("{} in {path} (checked: LIR)", plural(problems.len(), "problem"));
                Ok(false)
            }
        };
    }
    let build = build.unwrap_or_default();
    if matches!(form, "--json" | "--sarif") {
        let (mut ws, _) = open(files, &build, &wanted)?;
        let result = result_of(&mut ws, "check", form, &forms)?;
        return Ok(result["errors"] == 0);
    }
    let (mut ws, names) = open(files, &build, &wanted)?;
    let holes = open_places(&mut ws, &names)?;
    let names = everything(&ws, &names);
    let mut count = 0;
    let problems = ws.problems(&names.iter().map(|n| n.0.as_str()).collect::<Vec<_>>());
    for (name, path) in &names {
        let lines = Lines::new(&ws.modules[name].text);
        for d in &problems[name] {
            count += 1;
            let text = if form == "--text" { render::model(d, path, &lines) } else { render::human(d, path, &lines) };
            println!("{text}");
        }
    }
    holes.iter().for_each(|h| println!("{h}"));
    let open = if holes.is_empty() { String::new() } else { format!(" and {}", plural(holes.len(), "hole")) };
    let found = format!("{}{open}", plural(count, "problem"));
    let left = if UNCHECKED.is_empty() { String::new() } else { format!("; not checked yet: {}", UNCHECKED.join(", ")) };
    println!("{found} in {} (checked: {}{left})", plural(names.len(), "module"), CHECKED.join(", "));
    Ok(count == 0)
}

/// The form in which problems are asked for. `--explain` belongs to the one for tools.
fn form_of(options: &[String]) -> Result<&str, String> {
    let mut forms = options.iter().filter(|o| *o != "--explain");
    let form = forms.next().map_or(if options.is_empty() { "--human" } else { "--json" }, String::as_str);
    match forms.next() {
        Some(other) if other != form => Err(format!("`{form}` and `{other}` are two forms, and one is needed")),
        _ => Ok(form),
    }
}

/// Prints what a method of the protocol finds in the program, as JSON or as SARIF, and returns it.
fn result_of(ws: &mut Workspace, method: &str, form: &str, options: &[String]) -> Result<serde_json::Value, String> {
    let mut params = serde_json::Map::new();
    if options.iter().any(|o| o == "--explain") {
        params.insert("explain".into(), true.into());
    }
    let text = opoka_protocol::call(ws, method, &params).map_err(|e| e.json().to_string())?;
    let result: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if form == "--sarif" { println!("{}", sarif::log(&result)) } else { println!("{text}") }
    Ok(result)
}

/// The modules that are worked on, and behind them those of other packages.
fn everything(ws: &Workspace, own: &[(String, String)]) -> Vec<(String, String)> {
    own.iter().cloned().chain(ws.others.iter().map(|(m, p)| (m.clone(), p.clone()))).collect()
}

/// Reports what is wrong with the modules. Returns whether nothing is.
fn sound(ws: &Workspace, names: &[(String, String)]) -> bool {
    let names = &everything(ws, names)[..];
    let problems = ws.problems(&names.iter().map(|n| n.0.as_str()).collect::<Vec<_>>());
    let mut count = 0;
    for (name, path) in names {
        let lines = Lines::new(&ws.modules[name].text);
        for d in &problems[name] {
            eprintln!("{}", render::human(d, path, &lines));
            count += 1;
        }
    }
    if count > 0 {
        eprintln!("{} in {}", plural(count, "problem"), plural(names.len(), "module"));
    }
    count == 0
}

/// What each hole of the modules expects, and what is at hand there (HOL-2).
fn open_places(ws: &mut Workspace, names: &[(String, String)]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for (name, path) in names.iter().filter(|n| n.1.ends_with(".op")) {
        if !ws.modules[name].text.contains("todo(") {
            continue;
        }
        let params = serde_json::Map::from_iter([("module".to_string(), name.as_str().into())]);
        let text = opoka_protocol::call(ws, "holes", &params).map_err(|e| e.json().to_string())?;
        let found: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        for h in found["holes"].as_array().into_iter().flatten() {
            let word = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
            let list = |v: &serde_json::Value, f: &dyn Fn(&serde_json::Value) -> String| v.as_array().into_iter().flatten().map(f).collect::<Vec<_>>().join(", ");
            let note = h["note"].as_str().map_or(String::new(), |n| format!(" for \"{n}\""));
            let wants = h["expected"].as_str().map_or("nothing in particular".into(), |t| format!("`{t}`"));
            let effects = list(&h["effects"], &word);
            let names = list(&h["names"], &|n| format!("{}: {}", word(&n["name"]), word(&n["type"])));
            out.push(format!("{path}:{}: a hole{note} expects {wants}, with `effects [{effects}]`; there is {}", h["line"], if names.is_empty() { "no variable".into() } else { names }));
        }
    }
    Ok(out)
}

/// Reports the holes in the modules, which nothing that is released may have (HOL-4). Returns whether
/// there are none.
fn whole(ws: &Workspace, names: &[(String, String)]) -> bool {
    let names = &everything(ws, names)[..];
    let mut count = 0;
    for (name, path) in names {
        let lines = Lines::new(&ws.modules[name].text);
        let mut work = vec![&ws.modules[name].checked.tree];
        while let Some(n) = work.pop() {
            if n.kind == opoka_tree::Kind::Todo {
                let mut d = Diagnostic::error("HOL-4", n.span.start as usize, n.span.end as usize, "a program with holes can be checked, tested and interpreted, but not built");
                d.hint("fill it in; `opc call holes` says what it expects");
                eprintln!("{}", render::human(&d, path, &lines));
                count += 1;
            }
            work.extend(n.children());
        }
    }
    count == 0
}

/// Says why a program stopped, if it has not said so itself, and gives its status.
fn status(outcome: &Outcome) -> u8 {
    let (n, text) = why(outcome);
    text.into_iter().for_each(|t| eprintln!("{t}"));
    n
}

/// The status of a program that ends so, and why it stopped, if it has not said so itself.
fn why(outcome: &Outcome) -> (u8, Option<String>) {
    match outcome {
        Outcome::Returned => (0, None),
        Outcome::Failed => (1, None),
        Outcome::Stopped(Stop::Exit(n)) => (*n as u8, None),
        Outcome::Stopped(s) => {
            let text = match s {
                Stop::Trap { .. } | Stop::Exit(_) => None,
                Stop::Undefined { what, function } => Some(format!("undefined behaviour: {what}\n  in {function}")),
                Stop::Fuel => Some("the program ran for too long".into()),
                Stop::Unsupported { message, place } if place.is_empty() => Some(format!("not supported: {message}")),
                Stop::Unsupported { message, place } => Some(format!("not supported: {message}\n  at {place}")),
                Stop::Unknown { what, place } => Some(format!("a constant has no value: {what}\n  at {place}")),
                Stop::Stuck { threads } => Some(format!("the program is stuck, because every thread waits:\n  {}", threads.join("\n  "))),
            };
            (134, text)
        }
    }
}

/// Tries to prove each rule of a text.
fn proofs(path: &str, text: &str) -> Result<Vec<(opoka_opt::rules::Rule, Proof)>, String> {
    let solver = std::env::var("OPC_SOLVER").unwrap_or("z3".into());
    let rules = opoka_opt::rules::read(text).map_err(|e| format!("{path}, {e}"))?;
    rules.into_iter().map(|r| opoka_opt::prove::prove(&r, &solver, SOLVER_SECONDS).map(|p| (r, p))).collect()
}
/// How long the solver may think about one question.
const SOLVER_SECONDS: u32 = 300;

fn shown_proof(p: &Proof) -> String {
    match p {
        Proof::Proved(n) => format!("right for all numbers of {}", plural(*n, "combination") + " of types"),
        Proof::Wrong(e) => format!("wrong for {e}"),
        Proof::Unknown(e) => format!("not proved for {e}"),
    }
}

/// Proves rewrite rules.
fn rules(args: &[String]) -> Done {
    let (record, files) = match args {
        [r, out, files @ ..] if r == "--record" => (Some(out), files),
        _ => (None, args),
    };
    let own = ["the compiler's rules".to_string()];
    let mut kept = opoka_opt::prove::Record::default();
    let mut all = true;
    for path in if files.is_empty() { &own } else { files } {
        let text = if files.is_empty() { opoka_opt::RULES.to_string() } else { read(path)? };
        for (rule, proof) in proofs(path, &text)? {
            println!("{}: {}", rule.name, shown_proof(&proof));
            match proof {
                Proof::Proved(_) => kept.add(&rule),
                _ => all = false,
            }
        }
    }
    if let Some(out) = record {
        write(out, &kept.write())?;
    }
    Ok(all)
}

/// Prints a program as LIR or as graphs.
fn emit(args: &[String]) -> Done {
    let (how, args) = how(args)?;
    let (mut graphs, mut facts, mut llvm, mut tests) = (false, false, false, Vec::new());
    let (mut what, mut files) = (Make::Program, &args[..]);
    while let Some(option) = files.first().filter(|a| a.starts_with("--")) {
        match option.as_str() {
            "--mir" => graphs = true,
            "--test-facts" => facts = true,
            "--llvm" => llvm = true,
            "--object" => what = Make::Object,
            "--tests" => what = Make::Tests("test", &mut tests),
            other => return Err(format!("`opc emit` has no option `{other}`")),
        }
        files = &files[1..];
    }
    if let Some(path) = is_lir(files).filter(|_| !graphs) {
        let mut module = valid_lir(path, &how)?;
        if facts {
            opoka_lir::facts::test_facts(&mut module);
        }
        improve(&mut module, &how, None)?;
        print!("{}", if llvm { opoka_codegen_llvm::text(&module, path, how.cpu.as_ref())? } else { module.to_string() });
        return Ok(true);
    }
    let (ws, names) = open(&here("emit", files.to_vec())?, &how.build.clone().unwrap_or_default(), &how.wanted)?;
    if !sound(&ws, &names) {
        return Ok(false);
    }
    let mut shown = String::new();
    let mut module = translate(&ws, &names, what, graphs.then_some(&mut shown), false)?;
    if graphs {
        print!("{shown}");
        return Ok(true);
    }
    if facts {
        opoka_lir::facts::test_facts(&mut module);
    }
    improve(&mut module, &how, None)?;
    if llvm {
        let name = names.first().map_or("program", |n| n.0.as_str());
        print!("{}", opoka_codegen_llvm::text(&module, name, how.cpu.as_ref())?);
        return Ok(true);
    }
    print!("{module}");
    if let Some(first) = opoka_lir::verify(&module).first() {
        return Err(format!("this LIR is not valid, which is a mistake in the compiler: {first}"));
    }
    Ok(true)
}

/// A directory for files that are not kept, which is removed with everything in it.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new() -> Result<Scratch, String> {
        let at = std::env::temp_dir().join(format!("opc-{}", std::process::id()));
        std::fs::create_dir_all(&at).map_err(|e| format!("cannot create {}: {e}", at.display()))?;
        Ok(Scratch(at))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The status of a process as a shell gives it: 128 and the signal that ended it.
fn shell_status(s: std::process::ExitStatus) -> u8 {
    #[cfg(unix)]
    let signal = std::os::unix::process::ExitStatusExt::signal(&s);
    #[cfg(not(unix))]
    let signal: Option<i32> = None;
    s.code().unwrap_or(128 + signal.unwrap_or(0)) as u8
}

fn build(args: &[String]) -> Done {
    let (mut how, args) = how(args)?;
    let (mut what, mut out, mut files) = (Make::Program, None, Vec::new());
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--object" => what = Make::Object,
            "--shared" => what = Make::Shared,
            "--archive" => what = Make::Archive,
            "-o" => out = Some(args.next().ok_or("`-o` needs the name of what is made")?),
            other if other.starts_with('-') => return Err(format!("`opc build` has no option `{other}`")),
            _ => files.push(a),
        }
    }
    let files = here("build", files)?;
    if let Some(path) = is_lir(&files) {
        let stem = path.trim_end_matches(".lir");
        let out = out.unwrap_or(format!("{}{}", stem.rsplit(['/', '\\']).next().unwrap_or(stem), what.ending(how.build.as_ref().map_or(Target::host(), |b| b.target))));
        finish(valid_lir(path, &how)?, stem, store(), Path::new(&out), what.output(), &how, None)?;
        return Ok(true);
    }
    let out = match out {
        None if packages::is_package(&files[0]) => Some(packages::output(&files[0], &what, &how)?),
        out => out,
    };
    let (ws, names) = open(&files, &how.build.clone().unwrap_or_default(), &how.wanted)?;
    let out = out.unwrap_or(format!("{}{}", names[0].0.replace('.', "_"), what.ending(ws.build.target)));
    how.needs(&ws.libraries);
    // If this has been built before, nothing is wrong with it.
    let kept = Kept::of(&ws, &names, &what, &how)?;
    if let Some(k) = &kept && k.link(ws.build.target, Path::new(&out), what.output(), &how)? {
        return Ok(true);
    }
    if !sound(&ws, &names) || !whole(&ws, &names) {
        return Ok(false);
    }
    how.done("check");
    compile(&ws, &names, Path::new(&out), what, &how, kept.as_ref())?;
    Ok(true)
}

fn run(args: &[String]) -> ExitCode {
    let refuse = |e: &str| {
        eprintln!("opc: {e}");
        ExitCode::from(2)
    };
    // What comes after `--` is for the program.
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let words = args.get(end + 1..).unwrap_or_default();
    let (mut how, files) = match how(&args[..end]).and_then(|(how, files)| Ok((how, here("run", files)?))) {
        Ok(x) => x,
        Err(e) => return refuse(&e),
    };
    let files = &files[..];
    let start = |how: &How, program: &dyn Fn(&Path) -> Result<&'static Target, String>| {
        let done = Scratch::new().and_then(|dir| {
            // Windows starts only what has the right ending.
            let windows = how.build.as_ref().map_or(Target::host(), |b| b.target).is_windows();
            let out = dir.0.join(if windows { "program.exe" } else { "program" });
            let target = program(&out)?;
            how.start(target, &out)?.args(words).status().map_err(|e| e.to_string())
        });
        match done {
            Ok(s) => ExitCode::from(shell_status(s)),
            Err(e) => refuse(&e),
        }
    };
    if let Some(path) = is_lir(files) {
        // There is no interpreter for LIR.
        return start(&how, &|out| {
            let module = valid_lir(path, &how)?;
            let target = module.target;
            finish(module, path.trim_end_matches(".lir"), store(), out, Output::Program, &how, None).map(|()| target)
        });
    }
    let (ws, names) = match open(files, &how.build.clone().unwrap_or_default(), &how.wanted) {
        Ok(x) => x,
        Err(e) => return refuse(&e),
    };
    how.needs(&ws.libraries);
    if !sound(&ws, &names) {
        return ExitCode::from(2);
    }
    // The interpreter knows no machine that would start a program without a system.
    if how.native || !ws.build.target.hosted() {
        return start(&how, &|out| compile(&ws, &names, out, Make::Program, &how, None).map(|()| ws.build.target));
    }
    let outcome = opoka_query::with_program(&ws.inputs(), &ws.build.with_tests(false), |p| {
        let main = names.iter().find_map(|n| opoka_interp::main_of(p, &n.0))?;
        Some(opoka_interp::run(p, main, &mut System::new(words), u64::MAX, how.order.unwrap_or(0)))
    });
    match outcome {
        Some(ran) => ExitCode::from(status(&ran.outcome)),
        None => refuse(NO_MAIN),
    }
}

fn fix(args: &[String]) -> Done {
    let (Machine { build, wanted, .. }, args) = machine(args)?;
    let (dry_run, files) = if args.first().is_some_and(|a| a == "--dry-run") { (true, &args[1..]) } else { (false, &args[..]) };
    let (mut ws, names) = open(&here("fix", files.to_vec())?, &build.unwrap_or_default(), &wanted)?;
    let mut left = 0;
    for (name, path) in &names {
        let applied = ws.repair(name);
        for (line, title) in &applied {
            println!("{path}:{line}: {title}");
        }
        if !dry_run && !applied.is_empty() {
            write(path, &ws.modules[name].text)?;
        }
    }
    let problems = ws.problems(&names.iter().map(|n| n.0.as_str()).collect::<Vec<_>>());
    for (name, path) in &names {
        let lines = Lines::new(&ws.modules[name].text);
        for d in &problems[name] {
            println!("{}", render::human(d, path, &lines));
        }
        left += problems[name].len();
    }
    println!("{} left", if left == 1 { "1 problem".to_string() } else { format!("{left} problems") });
    Ok(left == 0)
}

fn lint(args: &[String]) -> Done {
    if args == ["--list"] {
        for l in opoka_diag::lint::LINTS {
            println!("{:<7} {:<18} {:<8} {}", l.code, l.name, l.level.name(), l.what);
        }
        return Ok(true);
    }
    let (Machine { build, wanted, .. }, args) = machine(args)?;
    let (mut forms, mut strict, mut fixes, mut levels, mut files) = (Vec::new(), false, false, Vec::new(), Vec::new());
    let mut args = args.iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--json" | "--text" | "--sarif" | "--explain" => forms.push(a.clone()),
            "--strict" => strict = true,
            "--fix" => fixes = true,
            "--off" | "--warning" | "--error" => {
                let name = args.next().ok_or_else(|| format!("`{a}` needs the name of a lint"))?;
                levels.push((name, opoka_diag::lint::Level::named(&a[2..]).expect("one of the three")));
            }
            _ => files.push(a.clone()),
        }
    }
    let form = form_of(&forms)?;
    let (mut ws, names) = open(&here("lint", files)?, &build.unwrap_or_default(), &wanted)?;
    for (name, level) in levels {
        ws.levels.set(name, level)?;
    }
    if fixes && sound(&ws, &names) {
        for (name, path) in &names {
            let applied = ws.tidy(name);
            for (line, title) in &applied {
                println!("{path}:{line}: {title}");
            }
            if !applied.is_empty() {
                write(path, &ws.modules[name].text)?;
            }
        }
    }
    if matches!(form, "--json" | "--sarif") {
        let v = result_of(&mut ws, "lint", form, &forms)?;
        return Ok(v["errors"] == 0 && !(strict && v["warnings"] != 0));
    }
    if !sound(&ws, &names) {
        return Ok(false);
    }
    let found = ws.lints(&names.iter().map(|n| n.0.as_str()).collect::<Vec<_>>());
    let (mut errors, mut warnings) = (0, 0);
    for (name, path) in &names {
        let lines = Lines::new(&ws.modules[name].text);
        for d in found.get(name).into_iter().flatten() {
            println!("{}", if form == "--text" { render::model(d, path, &lines) } else { render::human(d, path, &lines) });
            if d.severity == opoka_diag::Severity::Error { errors += 1 } else { warnings += 1 }
        }
    }
    println!("{} and {} in {}", plural(errors, "error"), plural(warnings, "warning"), plural(names.len(), "module"));
    Ok(errors == 0 && !(strict && warnings > 0))
}

fn plural(n: usize, what: &str) -> String {
    if n == 1 { format!("1 {what}") } else { format!("{n} {what}s") }
}

fn fmt(args: &[String]) -> Done {
    let (mode, files) = match args.first().map(String::as_str) {
        Some(mode @ ("--check" | "--write")) => (mode, &args[1..]),
        _ => ("--print", args),
    };
    let mut ok = true;
    for path in &packages::sources(here("fmt", files.to_vec())?)? {
        let text = read(path)?;
        let canonical = match opoka_syntax::module(&text) {
            Ok(tree) => opoka_syntax::print::print(&tree),
            Err(e) => {
                eprintln!("{path}:{e}");
                ok = false;
                continue;
            }
        };
        match mode {
            "--print" => print!("{canonical}"),
            "--check" if canonical != text => {
                println!("{path}");
                ok = false;
            }
            "--write" if canonical != text => {
                write(path, &canonical)?;
                println!("formatted {path}");
            }
            _ => {}
        }
    }
    Ok(ok)
}

fn edit(args: &[String]) -> Done {
    let (dry_run, files) = if args[0] == "--dry-run" { (true, &args[1..]) } else { (false, args) };
    let (mut ws, names) = open(files, &Build::default(), &Wanted::default())?;
    let mut envelope = String::new();
    std::io::stdin().read_to_string(&mut envelope).map_err(|e| format!("cannot read the edits: {e}"))?;
    let edits = opoka_syntax::edit::parse_envelope(&envelope).map_err(|(line, m)| format!("line {line} of the edits: {m}"))?;
    let done = match ws.edit(&edits, !dry_run) {
        Ok(done) => done,
        Err(EditError::Refused(refused)) => {
            for (i, r) in refused {
                eprintln!("{}\n    {r}", opoka_syntax::edit::header(&edits[i]));
            }
            return Ok(false);
        }
        Err(EditError::Broken { module, after }) => {
            let lines = Lines::new(&after.text);
            for d in &after.checked.diagnostics {
                eprintln!("{}", render::human(d, &module, &lines));
            }
            eprintln!("nothing was changed: after these edits, `{module}` would not parse or would have two declarations with one address");
            return Ok(false);
        }
    };
    for (name, path) in &names {
        if let Some((text, problems)) = done.modules.get(name) {
            if !dry_run {
                write(path, text)?;
            }
            println!("{} {path}", if dry_run { "would change" } else { "changed" });
            let lines = Lines::new(text);
            for d in problems {
                println!("{}", render::human(d, path, &lines));
            }
        }
    }
    for (decl, change) in &done.changed {
        println!("  {change:?} {decl}");
    }
    for decl in &done.recheck {
        println!("  check again: {decl}");
    }
    for (i, comments) in &done.lost_comments {
        for c in comments {
            println!("  comment gone with edit {}: {c}", i + 1);
        }
    }
    Ok(true)
}

fn next(path: &str) -> Done {
    use opoka_syntax::parser::{check_prefix, grammar, Prefix};
    match check_prefix("file", &read(path)?) {
        Prefix::Valid { next, .. } => {
            println!("valid prefix; may continue with: {}", grammar().describe_expected(&next));
            Ok(true)
        }
        Prefix::LexError(e) => {
            println!("{e}");
            Ok(false)
        }
        Prefix::SyntaxError(e) => {
            println!("not a valid prefix: {e}");
            Ok(false)
        }
    }
}

fn clean() -> Done {
    let count = Store::place().map_or(0, |root| Store::clear(&root));
    println!("removed {}", plural(count, "result"));
    Ok(true)
}

fn expand(path: &str) -> Done {
    let tree = opoka_syntax::module(&read(path)?).map_err(|e| format!("{path}:{e}"))?;
    print!("{}", opoka_syntax::derive::expanded_text(&tree));
    Ok(true)
}

fn explain_code(code: &str) -> Done {
    let e = explain::explain(code).ok_or_else(|| format!("the specification has no rule `{code}`; codes look like SYN-20"))?;
    println!("{}\n\n(specification/{})", e.rule, e.chapter);
    for x in e.examples {
        println!("\nThis program breaks it:\n\n{x}");
    }
    Ok(true)
}

fn call(args: &[String]) -> Done {
    let (Machine { build, wanted, .. }, args) = machine(args)?;
    call_for(&args, &build.unwrap_or_default(), &wanted)
}
fn call_for(args: &[String], build: &Build, wanted: &Wanted) -> Done {
    let method = args.first().ok_or("`opc call` needs a method")?;
    let (params, files) = match args.get(1) {
        Some(p) if p.trim_start().starts_with('{') => (p.as_str(), &args[2..]),
        _ => ("{}", &args[1..]),
    };
    let params = serde_json::from_str(params).map_err(|e| format!("PARAMS is not a JSON object: {e}"))?;
    let (mut ws, _) = open(files, build, wanted)?;
    match opoka_protocol::call(&mut ws, method, &params) {
        Ok(result) => {
            println!("{result}");
            Ok(true)
        }
        Err(e) => {
            println!("{}", e.json());
            Ok(false)
        }
    }
}

/// Serves an editor. A file belongs to the package around it, and one that is in none is a program of its own.
fn lsp() -> Done {
    let load = |file: &Path| {
        let mut ws = Workspace { store: store(), ..Workspace::default() };
        let own = match file.parent().and_then(opoka_package::find) {
            Some(dir) => packages::open(&mut ws, &dir.to_string_lossy(), &Wanted::default())?,
            None => Vec::new(),
        };
        // An editor names files without `..`.
        let whole = |p: &str| {
            let mut out = std::path::PathBuf::new();
            for part in std::path::absolute(p).unwrap_or_else(|_| p.into()).components() {
                if part == std::path::Component::ParentDir {
                    out.pop();
                } else {
                    out.push(part);
                }
            }
            out
        };
        let mut files: std::collections::BTreeMap<String, std::path::PathBuf> = own.into_iter().map(|(m, p)| (m, whole(&p))).collect();
        let name_of = |p: &Path| p.to_string_lossy().replace('\\', "/").to_lowercase();
        if !files.values().any(|f| name_of(f) == name_of(file)) {
            let name = file.file_stem().and_then(|s| s.to_str()).ok_or("a module has a name")?.to_string();
            ws = Workspace { store: store(), ..Workspace::default() };
            ws.open(&name, std::fs::read_to_string(file).unwrap_or_default());
            files = [(name, file.to_path_buf())].into();
        }
        Ok(opoka_lsp::Project { workspace: ws, files })
    };
    let library = Store::place().map(|p| p.join("library"));
    Ok(opoka_lsp::serve(std::io::stdin(), std::io::stdout().lock(), opoka_lsp::Outside { load: &load, library }))
}

fn tokens(path: &str) -> Done {
    let lexed = opoka_syntax::lexer::lex(&read(path)?).map_err(|e| format!("{path}:{e}"))?;
    for t in &lexed.tokens {
        println!("{}:{}\t{}\t{}", t.line, t.col, t.kind_name(), t.text);
    }
    Ok(true)
}
