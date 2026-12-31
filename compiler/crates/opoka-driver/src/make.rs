//! From checked modules, or from a text of LIR, to what is made of them: machine code, and what a linker
//! makes of that.

use crate::{machine, proofs, read, shown_proof, write, Machine};
use opoka_codegen_llvm::Cpu;
use opoka_link::{Image, Tools};
use opoka_lower::{Job, Start};
use opoka_mir::Layouts;
use opoka_opt::prove::Proof;
use opoka_protocol::Workspace;
use opoka_query::Store;
use opoka_target::{Build, Features, Target, TARGETS};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// What is made.
pub enum Make<'m> {
    /// An executable that starts `main`, or without a system the program that the machine starts.
    Program,
    /// An object file with what the files export.
    Object,
    /// A library with that, which programs load when they start or later.
    Shared,
    /// A library with that, which is linked into programs.
    Archive,
    /// An executable that runs one of the functions with an attribute by its number. The list gets their names.
    Tests(&'static str, &'m mut Vec<String>),
}

impl Make<'_> {
    /// What the name of the file ends with.
    pub fn ending(&self, target: &Target) -> &'static str {
        match self {
            Make::Program | Make::Tests(..) if target.is_windows() => ".exe",
            Make::Shared if target.is_windows() => ".dll",
            Make::Archive if target.is_windows() => ".lib",
            Make::Shared if target.is_guest() => ".wasm",
            Make::Program | Make::Tests(..) => "",
            Make::Object => ".o",
            Make::Shared => ".so",
            Make::Archive => ".a",
        }
    }
    /// The same for what it is made of when that is there.
    pub fn output(&self) -> Output {
        match self {
            Make::Program | Make::Tests(..) => Output::Program,
            Make::Object => Output::Object,
            Make::Shared => Output::Shared,
            Make::Archive => Output::Archive,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Output {
    Program,
    Object,
    Shared,
    Archive,
}

/// The file, if it is the only one and holds LIR.
pub fn is_lir(files: &[String]) -> Option<&str> {
    match files {
        [one] if one.ends_with(".lir") => Some(one),
        _ => None,
    }
}

/// Reads a module of LIR, or says what is wrong with it.
pub fn read_lir(path: &str, build: Option<&Build>) -> Result<Result<opoka_lir::Module, Vec<String>>, String> {
    let text = read(path)?;
    let (mut m, places) = match opoka_lir::parse_with_places(&text) {
        Ok(x) => x,
        Err(e) => return Ok(Err(vec![format!("{path}:{e}")])),
    };
    let problems: Vec<String> = opoka_lir::verify(&m).iter().map(|x| {
        let (line, column) = places.of(&text, x);
        format!("{path}:{line}:{column}: LIR-{}: {}", x.rule, x.what)
    }).collect();
    if let Some(b) = build {
        let said = text.lines().any(|l| l.trim_start().starts_with("target "));
        // A processor may have more than the text asks for.
        if said && (m.target != b.target || !b.features.include(&m.features)) {
            let features = if m.features.is_empty() { String::new() } else { format!(" with {}", m.features) };
            return Err(format!("{path} is for {}{features}, as its second line says, and for nothing else", m.target));
        }
        (m.target, m.features) = (b.target, b.features.clone());
    }
    Ok(if problems.is_empty() { Ok(m) } else { Err(problems) })
}
/// The same for a command that needs valid LIR.
pub fn valid_lir(path: &str, how: &How) -> Result<opoka_lir::Module, String> {
    read_lir(path, how.build.as_ref())?.map_err(|p| format!("{path} is not valid:\n{}", p.join("\n")))
}

/// How machine code is made.
#[derive(Default)]
pub struct How {
    /// The machine that it is for, if that is said.
    pub build: Option<Build>,
    /// Machine code instead of the interpreter.
    pub native: bool,
    pub release: bool,
    /// Whether a debugger finds the variables.
    pub debug: bool,
    policy: Option<String>,
    decisions: Option<String>,
    rules: Vec<String>,
    profile: Option<String>,
    profile_to: Option<String>,
    without: Vec<String>,
    /// `llvm` or `cranelift`.
    backend: Option<String>,
    /// One processor that the code is for.
    pub cpu: Option<Cpu>,
    /// Where a program without a system goes in memory.
    image: Image,
    /// Object files, libraries and assembly that become part of what is made.
    with: Vec<PathBuf>,
    /// Libraries of the system by their names, and where else to look for them.
    libraries: Vec<String>,
    places: Vec<PathBuf>,
    /// The order in which threads run in the interpreter, or how many orders a test tries.
    pub order: Option<u64>,
    pub orders: Option<u64>,
    /// Features of the package.
    pub wanted: opoka_package::Wanted,
    /// A program for Windows has windows, and needs no console.
    pub window: bool,
    /// How long each part of a build takes, if that is asked for.
    pub times: Option<Times>,
}

/// Says after each part of a build how long it took.
pub struct Times(std::sync::Mutex<std::time::Instant>);

impl How {
    /// Nothing is asked of the optimiser that is not usual.
    fn is_plain(&self) -> bool {
        self.policy.is_none() && self.decisions.is_none() && self.rules.is_empty() && self.profile.is_none() && self.profile_to.is_none() && self.without.is_empty()
    }
    /// A part of the build is done.
    pub fn done(&self, part: &str) {
        if let Some(t) = &self.times {
            let now = std::time::Instant::now();
            eprintln!("{:8.1} ms  {part}", (now - std::mem::replace(&mut *t.0.lock().expect("no build panics here"), now)).as_secs_f64() * 1000.0);
        }
    }
    /// Links libraries that packages say they need.
    pub fn needs(&mut self, libraries: &[String]) {
        self.native |= !libraries.is_empty();
        for l in libraries {
            if !self.libraries.contains(l) {
                self.libraries.push(l.clone());
            }
        }
    }
    /// What starts a program. It finds the shared libraries where the linker has found them.
    pub fn start(&self, target: &'static Target, program: &Path) -> Result<std::process::Command, String> {
        let mut c = opoka_link::runner(target, program)?;
        let shared = self.with.iter().filter(|p| !p.extension().is_some_and(|e| e == "o" || e == "a" || e == "s"));
        let mut places: Vec<PathBuf> = shared.filter_map(|p| Some(p.parent()?.to_path_buf())).chain(self.places.iter().cloned()).collect();
        if !places.is_empty() {
            places.iter_mut().filter(|p| p.as_os_str().is_empty()).for_each(|p| *p = ".".into());
            places.extend(std::env::var_os("LD_LIBRARY_PATH").iter().flat_map(std::env::split_paths));
            c.env("LD_LIBRARY_PATH", std::env::join_paths(places).map_err(|e| e.to_string())?);
        }
        Ok(c)
    }
}

/// Takes the options about machine code out of the arguments.
pub fn how(args: &[String]) -> Result<(How, Vec<String>), String> {
    let (Machine { build, cpu, wanted }, args) = machine(args)?;
    let (mut how, mut rest) = (How { build, cpu, wanted, ..How::default() }, Vec::new());
    let mut args = args.iter();
    while let Some(a) = args.next() {
        let mut value = || args.next().cloned().ok_or_else(|| format!("`{a}` needs a value"));
        let number = |text: String| -> Result<u64, String> {
            let n = text.strip_prefix("0x").map_or_else(|| text.parse(), |h| u64::from_str_radix(h, 16));
            n.map_err(|_| format!("`{a}` needs a number, such as `65536` or `0x10000`, and this is `{text}`"))
        };
        match a.as_str() {
            "--native" => how.native = true,
            "--times" => how.times = Some(Times(std::time::Instant::now().into())),
            "--debug" => (how.native, how.debug) = (true, true),
            "--release" => (how.native, how.release) = (true, true),
            "--policy" => how.policy = Some(value()?),
            "--decisions" => how.decisions = Some(value()?),
            "--rules" => how.rules.push(value()?),
            "--profile" => how.profile = Some(value()?),
            "--profile-to" => (how.native, how.profile_to) = (true, Some(value()?)),
            "--at" => how.image.at = Some(number(value()?)?),
            "--window" => (how.native, how.window) = (true, true),
            "--stack" => how.image.stack = Some(number(value()?)?),
            "--order" => how.order = Some(number(value()?)?),
            "--orders" => how.orders = Some(number(value()?)?),
            "--script" => how.image.script = Some(value()?.into()),
            "--backend" => {
                let name = value()?;
                if name != "llvm" && name != "cranelift" {
                    return Err(format!("there is no backend `{name}`; there are `llvm` and `cranelift`"));
                }
                (how.native, how.backend) = (true, Some(name));
            }
            "--without" => {
                how.without = value()?.split(',').map(String::from).collect();
                if let Some(w) = how.without.iter().find(|w| !opoka_opt::PASSES.contains(&w.as_str())) {
                    return Err(format!("the optimiser has no pass `{w}`; it has {}", opoka_opt::PASSES.join(", ")));
                }
            }
            "-l" => how.libraries.push(value()?),
            "-L" => how.places.push(value()?.into()),
            name if name.starts_with("-l") => how.libraries.push(name[2..].into()),
            name if name.starts_with("-L") => how.places.push(name[2..].into()),
            name if !name.starts_with('-') && is_part(name) && rest.last().is_none_or(|x| x != "-o") => how.with.push(name.into()),
            _ => rest.push(a.clone()),
        }
    }
    // The interpreter has no use for them.
    how.native |= !how.with.is_empty() || !how.libraries.is_empty() || !how.places.is_empty();
    if how.native && (how.order.is_some() || how.orders.is_some()) {
        return Err("`--order` and `--orders` are for the interpreter: with machine code, the system chooses the order in which threads run".into());
    }
    if how.debug && (how.release || how.backend.as_deref() == Some("llvm")) {
        return Err("`--debug` keeps variables where a debugger finds them, which `--release` and LLVM do not".into());
    }
    if !how.release && (how.policy.is_some() || how.decisions.is_some() || !how.without.is_empty() || !how.rules.is_empty() || how.profile.is_some()) {
        return Err("options of the optimiser need `--release`".into());
    }
    let windows = how.build.as_ref().map_or(Target::host(), |b| b.target).is_windows();
    if how.window && !windows {
        return Err("`--window` is for programs for Windows; choose `--target x86_64-windows`".into());
    }
    if how.image != (Image { stack: how.image.stack.filter(|_| windows), ..Image::default() }) && how.build.as_ref().is_none_or(|b| b.target.hosted()) {
        return Err("`--at`, `--stack` and `--script` say where a program without an operating system goes in memory; choose a target such as `--target aarch64-none`".into());
    }
    Ok((how, rest))
}

/// Whether a file is no text of Opoka but something for the linker: an object file, a library or assembly.
fn is_part(name: &str) -> bool {
    // A shared library can have its version behind its name.
    let shared = name.rsplit('/').next().and_then(|n| n.split_once(".so")).is_some_and(|(_, v)| v.bytes().all(|b| b == b'.' || b.is_ascii_digit()));
    shared || [".o", ".a", ".s", ".obj", ".lib", ".dll"].iter().any(|e| name.ends_with(e))
}

fn is_dll(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "dll")
}

/// Optimises a module, if that is asked for.
pub fn improve(module: &mut opoka_lir::Module, how: &How, store: Option<&Store>) -> Result<(), String> {
    if let Some(path) = &how.profile {
        let bytes = std::fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))?;
        opoka_opt::profile::apply(module, &bytes).map_err(|e| format!("{path}: {e}"))?;
    }
    if let Some(path) = &how.profile_to {
        opoka_opt::profile::count(module, path)?;
    }
    if !how.release {
        return Ok(());
    }
    let mut options = opoka_opt::Options { without: how.without.clone(), ..opoka_opt::Options::default() };
    if let Some(path) = &how.policy {
        options.decisions = opoka_opt::decide::Decisions::read(&read(path)?).map_err(|e| format!("{path}, {e}"))?;
    }
    if !how.rules.is_empty() {
        let mut list = std::mem::take(&mut options.rules.list);
        for path in &how.rules {
            for (rule, proof) in proofs(path, &read(path)?)? {
                if !matches!(proof, Proof::Proved(_)) {
                    return Err(format!("{path}: the rule `{}` is not used, because it is {}", rule.name, shown_proof(&proof)));
                }
                list.push(rule);
            }
        }
        options.rules = opoka_opt::rules::Rules::new(list);
    }
    // What earlier builds of the same program have made of its functions.
    let store = store.filter(|_| how.is_plain()).map(|s| {
        let here = std::env::current_dir().unwrap_or_default();
        let first = module.files.first().map_or("", String::as_str);
        (s, opoka_query::store::key(&[b"functions", here.as_os_str().as_encoded_bytes(), first.as_bytes(), module.target.name.as_bytes(), module.features.to_string().as_bytes()]))
    });
    let earlier = store.as_ref().map(|(s, key)| s.get(key).unwrap_or_default());
    options.kept = earlier.as_deref().map(opoka_opt::kept::Kept::read);
    options.recheck = std::env::var_os("OPC_RECHECK").is_some_and(|v| !v.is_empty());
    opoka_opt::optimise(module, &mut options).map_err(|e| format!("the optimiser has made something invalid, which is a mistake in the compiler: {e}"))?;
    if let (Some((s, key)), Some(kept), Some(earlier)) = (store, &options.kept, earlier) {
        let now = kept.write();
        if now != earlier {
            s.put(&key, &now);
        }
        if how.times.is_some() {
            let (used, all) = kept.used();
            eprintln!("             {used} of {all} functions as an earlier build has optimised them");
        }
    }
    for p in options.decisions.problems() {
        eprintln!("opc: {}, {p}", how.policy.as_deref().unwrap_or_default());
    }
    if let Some(path) = &how.decisions {
        write(path, &options.decisions.write())?;
    }
    Ok(())
}

/// What a program without a system does when it traps.
const HANDLER: &str = "fn(report: &core.trap.TrapReport) effects [io] -> never";

pub const NO_MAIN: &str = "there is no `fn main()` in these files (MOD-17)";

/// The program that the files make, as LIR. `graphs` gets the text of the graphs that it is made of.
pub fn translate(ws: &Workspace, names: &[(String, String)], what: Make, mut graphs: Option<&mut String>, variables: bool) -> Result<opoka_lir::Module, String> {
    let target = ws.build.target;
    opoka_query::with_program(&ws.inputs(), &ws.build.with_tests(matches!(what, Make::Tests(..))), |p| {
        let layouts = Layouts::new(&p.cx);
        let mut found = Vec::new();
        let one = |role: &str, form: &str| p.cx.marked(role).first().copied().ok_or_else(|| format!("a program for {target} has a function marked `@{role}`, of the type `{form}` (ATT-8)"));
        let start = match what {
            Make::Tests(role, list) if target.hosted() => {
                found.extend(names.iter().flat_map(|n| opoka_interp::marked(p, &n.0, role)));
                list.extend(found.iter().map(|t| p.cx.path(*t)));
                Start::Tests(&found)
            }
            Make::Tests(..) => return Err(format!("nothing on {target} can run single tests; `opc test` without `--native` runs them in the interpreter")),
            // The page that loads a module calls what it exports. What it does when it traps, it says itself.
            Make::Shared if target.is_guest() => {
                one("trap_handler", HANDLER)?;
                Start::Exports
            }
            Make::Object | Make::Shared | Make::Archive => Start::Exports,
            Make::Program if target.hosted() => Start::Main(names.iter().find_map(|n| opoka_interp::main_of(p, &n.0)).ok_or(NO_MAIN)?),
            Make::Program => {
                let entry = one("entry", "fn() -> never")?;
                one("trap_handler", HANDLER)?;
                Start::Entry(entry)
            }
        };
        let files = names.iter().cloned().collect();
        let names = graphs.is_some().then(|| opoka_mir::text::Names::new(&layouts));
        let mut see = |_: &opoka_mir::mir::Instance, m: &opoka_mir::mir::Mir| {
            if let (Some(out), Some(names)) = (&mut graphs, &names) {
                out.push_str(&names.write(m));
                out.push('\n');
            }
        };
        opoka_lower::lower(p, &layouts, Job { start, files: &files, graphs: Some(&mut see), variables }).map_err(shown)
    })
}

fn shown(e: opoka_lower::Failed) -> String {
    match e.place.as_str() {
        "" => e.message,
        place => format!("{}\n  at {place}", e.message),
    }
}

/// What machine code calls where no C library and no library of a C compiler is: those functions of `core.support`, or of another
/// module that has them for a system, whose names are wanted.
fn support(target: &'static Target, features: &Features, wanted: &BTreeSet<String>, from: &'static str) -> Result<opoka_lir::Module, String> {
    let build = Build { features: features.clone(), ..Build::new(target, false) };
    opoka_query::with_program(&[], &build, |p| {
        let layouts = Layouts::new(&p.cx);
        opoka_lower::lower(p, &layouts, Job { start: Start::Library(from, wanted), files: &Default::default(), graphs: None, variables: false }).map_err(shown)
    })
}

/// Code for a kernel has no floats and no vectors.
fn without_floats(m: &opoka_lir::Module) -> Result<(), String> {
    let Some((f, at)) = m.floats().filter(|_| m.target.kernel) else { return Ok(()) };
    let f = &m.functions[f.index()];
    let name = if f.shown.is_empty() { &f.name } else { &f.shown };
    let place = m.files.get(at.file as usize).filter(|_| at.line != 0).map_or(String::new(), |file| format!("\n  at {file}:{}:{}", at.line, at.column));
    Err(format!("`{name}` uses floats, and their registers belong to the programs that a kernel runs, so code for {} leaves them alone{place}", m.target))
}

/// Machine code for the files.
pub fn compile(ws: &Workspace, names: &[(String, String)], out: &Path, what: Make, how: &How, kept: Option<&Kept>) -> Result<(), String> {
    let output = what.output();
    let module = translate(ws, names, what, None, how.debug)?;
    how.done("lower to LIR");
    let name = names.first().map_or("program", |n| n.0.as_str());
    finish(module, name, ws.store.clone(), out, output, how, kept)
}

/// Where the object files of a program are kept, for a build in which nothing at all has changed.
pub struct Kept {
    store: Store,
    key: String,
}

impl Kept {
    /// The place for a build, by everything that it depends on; none if it is of a kind that is not kept.
    pub fn of(ws: &Workspace, names: &[(String, String)], what: &Make, how: &How) -> Result<Option<Kept>, String> {
        let output = what.output();
        // For Windows, more is added to a program before it is linked.
        let kind = matches!(what, Make::Program | Make::Shared) && ws.build.target.hosted() && !ws.build.target.is_windows();
        let Some(store) = ws.store.clone().filter(|_| how.is_plain() && kind) else { return Ok(None) };
        let clang = with_llvm(ws.build.target, how)?;
        let mut parts: Vec<String> = vec!["objects".into(), format!("{:?} {:?} {} {} {}", ws.build, output, how.release, how.debug, stays_whole(output, ws.build.target, how))];
        parts.extend([format!("{clang:?}"), format!("{:?}", how.cpu), format!("{names:?}")]);
        for (name, m) in &ws.modules {
            parts.extend([name.clone(), ws.files.get(name).cloned().unwrap_or_default(), m.text.clone()]);
        }
        let parts: Vec<&[u8]> = parts.iter().map(|p| p.as_bytes()).collect();
        Ok(Some(Kept { store, key: opoka_query::store::key(&parts) }))
    }

    /// Links what is kept. The answer is whether there was something.
    pub fn link(&self, target: &'static Target, out: &Path, output: Output, how: &How) -> Result<bool, String> {
        let Some(all) = self.store.get(&self.key) else { return Ok(false) };
        let (mut made, mut objects, mut rest) = (Files(Vec::new()), Vec::new(), &all[..]);
        while let Some((size, more)) = rest.split_first_chunk::<8>() {
            let Some((object, more)) = more.split_at_checked(u64::from_le_bytes(*size) as usize) else { return Ok(false) };
            objects.push(made.write(out, &format!("opc.{}.o", objects.len()), object)?);
            rest = more;
        }
        how.done("find what an earlier build has made");
        add_parts(&mut objects, &mut made, target, how, out)?;
        let done = link(&objects, &mut made, target, output, how, out, false, &[]);
        how.done("link");
        done.map(|()| true)
    }

    fn put(&self, objects: &[PathBuf]) {
        let mut all = Vec::new();
        for path in objects {
            let Ok(bytes) = std::fs::read(path) else { return };
            all.extend((bytes.len() as u64).to_le_bytes());
            all.extend(bytes);
        }
        self.store.put(&self.key, &all);
    }
}

/// Whether a module goes to LLVM in one piece. The names of its parts are seen by everything that is linked with them, so
/// nothing from elsewhere may be there.
fn stays_whole(output: Output, target: &Target, how: &How) -> bool {
    !matches!(output, Output::Program | Output::Shared) || !target.hosted() || !how.with.is_empty()
}

/// Whether LLVM makes the machine code, and then what Clang says about itself.
fn with_llvm(target: &Target, how: &How) -> Result<Option<String>, String> {
    Ok(match how.backend.as_deref() {
        Some("cranelift") if target.is_guest() || target.is_windows() => return Err(format!("Cranelift makes no code for {target}; LLVM does")),
        _ if target.is_guest() || target.is_windows() => Some(opoka_codegen_llvm::available().map_err(|e| format!("only LLVM makes code for {target}, and {e}"))?),
        Some("llvm") => Some(opoka_codegen_llvm::available()?),
        None if how.release => opoka_codegen_llvm::available().map_err(|e| eprintln!("opc: Cranelift makes the machine code, because {e}")).ok(),
        _ => None,
    })
}

/// Machine code for a module of LIR, and what the linker makes of it.
pub fn finish(mut module: opoka_lir::Module, name: &str, store: Option<Store>, out: &Path, output: Output, how: &How, kept: Option<&Kept>) -> Result<(), String> {
    let target = module.target;
    if !target.has_code() {
        return Err(format!("this compiler makes no machine code for {target}, only for {}", TARGETS.iter().filter(|t| t.has_code()).map(|t| t.name).collect::<Vec<_>>().join(", ")));
    }
    if output == Output::Shared && !target.hosted() && !target.is_guest() {
        return Err(format!("nothing on {target} loads a shared library; `--archive` makes one that is linked into programs"));
    }
    let is_library = |p: &&PathBuf| !p.extension().is_some_and(|e| e == "o" || e == "s");
    let named = how.libraries.first().map(|l| format!("`-l {l}`"));
    if let Some(library) = how.with.iter().find(is_library).map(|p| p.display().to_string()).or(named.clone()).filter(|_| output == Output::Archive) {
        return Err(format!("a library has no other libraries in it; {library} is linked into the programs that use this one"));
    }
    if let Some(library) = named.filter(|_| output == Output::Object || !target.hosted()) {
        return Err(match output {
            Output::Object => format!("an object file has no libraries in it; {library} belongs to the program that it becomes part of"),
            _ => format!("there is no library of the system on {target}, so {library} means nothing there"),
        });
    }
    without_floats(&module)?;
    let exports: Vec<String> = module.functions.iter().filter(|f| f.linkage == opoka_lir::Linkage::Export && f.is_defined()).map(|f| f.name.clone()).collect();
    let sections = module.data.iter().map(|d| &d.section).chain(module.functions.iter().map(|f| &f.attributes.section));
    let notes = sections.flatten().any(|s| s.starts_with(".note."));
    improve(&mut module, how, store.as_ref())?;
    if how.release {
        how.done("optimise");
    }
    let llvm = with_llvm(target, how)?;
    let mut made = Files(Vec::new());
    // What is one object file goes where it belongs at once, and needs no linker.
    let alone = (output == Output::Object && how.with.is_empty() && target.hosted()).then(|| out.to_path_buf());
    let mut objects = code(&module, name, store.clone(), llvm.clone(), stays_whole(output, target, how), how, &mut made, out, alone.as_deref())?;
    how.done("make machine code");
    if alone.is_some() && objects.len() == 1 {
        return Ok(());
    }
    if let Some(k) = kept {
        k.put(&objects);
    }
    add_parts(&mut objects, &mut made, target, how, out)?;
    if !target.hosted() || target.is_windows() && matches!(output, Output::Program | Output::Shared) {
        let (mut wanted, mut parts) = (BTreeSet::new(), Vec::new());
        // What Windows starts.
        let start = (target.is_windows() && output == Output::Program).then(|| "opoka_start".to_string());
        // What is added may ask for more.
        loop {
            let all: Vec<&Path> = objects.iter().chain(&parts).map(PathBuf::as_path).filter(|p| !is_dll(p)).collect();
            let mut more = opoka_link::missing(&all)?;
            more.extend(start.clone());
            if more.is_subset(&wanted) {
                break;
            }
            wanted.extend(more);
            parts.clear();
            for from in if target.is_windows() { &["core.support", "std.windows"][..] } else { &["core.support"] } {
                let mut m = support(target, &module.features, &wanted, from)?;
                if m.functions.is_empty() {
                    continue;
                }
                improve(&mut m, &How { release: how.release, ..How::default() }, store.as_ref())?;
                let part = out.with_file_name(format!("{}.{from}", out.file_name().unwrap_or_default().to_string_lossy()));
                parts.extend(code(&m, from, store.clone(), llvm.clone(), true, how, &mut made, &part, None)?);
            }
            if parts.is_empty() {
                break;
            }
        }
        objects.extend(parts);
    }
    if let (Output::Object, true, [one]) = (output, how.with.is_empty(), &objects[..]) {
        return std::fs::rename(one, out).map_err(|e| format!("cannot write {}: {e}", out.display()));
    }
    let linked = link(&objects, &mut made, target, output, how, out, notes, &exports);
    how.done("link");
    linked
}

fn tools(target: &'static Target, how: &How) -> Result<Tools, String> {
    let mut t = Tools::of(target)?;
    t.mixed = !how.with.is_empty() || !how.libraries.is_empty() || how.image.script.is_some();
    t.places = how.places.clone();
    Ok(t)
}

/// Adds the files that somebody wants to have in the program.
fn add_parts(objects: &mut Vec<PathBuf>, made: &mut Files, target: &'static Target, how: &How, out: &Path) -> Result<(), String> {
    for path in &how.with {
        if !path.exists() {
            return Err(format!("cannot read {}: there is no such file", path.display()));
        }
        if path.extension().is_some_and(|e| e == "s") {
            let object = made.name(out, &format!("{}.o", objects.len()));
            tools(target, how)?.assemble(path, &object).map_err(|problems| problems.iter().map(|(line, why)| format!("{}{}: {why}", path.display(), line.map_or(String::new(), |l| format!(":{l}")))).collect::<Vec<_>>().join("\n"))?;
            objects.push(object);
        } else {
            objects.push(path.clone());
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn link(objects: &[PathBuf], made: &mut Files, target: &'static Target, output: Output, how: &How, out: &Path, notes: bool, exports: &[String]) -> Result<(), String> {
    let mut tools = tools(target, how)?;
    let mut objects: Vec<&Path> = objects.iter().map(PathBuf::as_path).collect();
    let mut libraries = how.libraries.clone();
    libraries.push("m".into());
    if target.is_windows() && output != Output::Object {
        // A DLL is looked into, and what it has gets into no program.
        let (dlls, others) = objects.into_iter().partition::<Vec<_>, _>(|p| is_dll(p));
        objects = others;
        for dll in dlls {
            tools.places.push(dll.parent().unwrap_or(Path::new("")).into());
            libraries.extend(dll.file_stem().map(|n| n.to_string_lossy().into_owned()));
        }
        use opoka_link::windows::{self, Kind};
        if output == Output::Archive {
            return windows::archive(&tools, &objects, out);
        }
        let kind = if output == Output::Shared { Kind::Shared } else if how.window { Kind::Window } else { Kind::Console };
        // As much as Linux gives a program at first.
        let stack = how.image.stack.unwrap_or(0x80_0000).next_multiple_of(4096);
        let shown: Vec<&str> = exports.iter().map(String::as_str).collect();
        return windows::link(&tools, &objects, &libraries, &shown, kind, stack, out, &mut |ending| made.name(out, ending));
    }
    match output {
        Output::Object if target.is_windows() => Err(format!("object files for {target} cannot be joined to one; `--archive` makes a library of them")),
        Output::Object => tools.join(&objects, out),
        Output::Archive => tools.archive(&objects, out),
        Output::Shared | Output::Program if target.is_guest() => {
            if how.image.at.is_some() || how.image.script.is_some() {
                return Err(format!("a program for {target} has a memory of its own, so `--at` and `--script` have no meaning for it; `--stack` has"));
            }
            tools.module(&objects, &exports.iter().map(String::as_str).collect::<Vec<_>>(), how.image.stack.unwrap_or(0x10_0000).next_multiple_of(16), out)
        }
        Output::Shared => tools.shared(&objects, &libraries, out),
        Output::Program if target.hosted() => tools.executable(&objects, &libraries, out),
        Output::Program => {
            let script = made.write(out, "opc.ld", how.image.script(target, notes)?.as_bytes())?;
            tools.image(&objects, &script, out)
        }
    }
}

/// Makes object files of a module, next to `out`: one, and one more for assembly that Cranelift does not take. If
/// there is only one, it can go to `alone`. LLVM can make several of a large module, unless it has to stay `whole`.
#[allow(clippy::too_many_arguments)]
fn code(module: &opoka_lir::Module, name: &str, store: Option<Store>, llvm: Option<String>, whole: bool, how: &How, made: &mut Files, out: &Path, alone: Option<&Path>) -> Result<Vec<PathBuf>, String> {
    if let Some(clang) = llvm {
        // The names of the parts are seen by everything that is linked with them, so nothing from elsewhere may be there.
        let parts = if whole { Vec::new() } else { opoka_opt::parts::split(module) };
        let count = parts.len().max(1);
        let part = |i: usize| parts.get(i).unwrap_or(module);
        let ending = |i: usize, kind: &str| if parts.is_empty() { format!("opc.{kind}") } else { format!("opc.{i}.{kind}") };
        let texts: Vec<PathBuf> = (0..count).map(|i| made.name(out, &ending(i, "ll"))).collect();
        let objects: Vec<PathBuf> = (0..count).map(|i| alone.map_or_else(|| made.name(out, &ending(i, "o")), Path::to_path_buf)).collect();
        let cannot = |path: &Path, e: std::io::Error| format!("cannot write {}: {e}", path.display());
        let ready: Result<Vec<()>, String> = opoka_target::together((0..count).collect(), |_, i: usize| {
            let text = opoka_codegen_llvm::text(part(i), name, how.cpu.as_ref())?;
            let cpu = how.cpu.as_ref().map_or("", |c| &c.name);
            let key = opoka_query::store::key(&[b"llvm", clang.as_bytes(), module.target.name.as_bytes(), cpu.as_bytes(), text.as_bytes()]);
            if let Some(kept) = store.as_ref().and_then(|s| s.get(&key)) {
                return std::fs::write(&objects[i], kept).map_err(|e| cannot(&objects[i], e));
            }
            std::fs::write(&texts[i], text).map_err(|e| cannot(&texts[i], e))?;
            opoka_codegen_llvm::compile(&texts[i], &objects[i], module.target, how.cpu.as_ref())?;
            if let Some(s) = &store && let Ok(bytes) = std::fs::read(&objects[i]) {
                s.put(&key, &bytes);
            }
            Ok(())
        }).into_iter().collect();
        return match ready {
            Ok(_) => Ok(objects),
            // Clang does not say where a wrong instruction comes from. The other way to an object does.
            Err(e) if e.contains("<inline asm>") => code(module, name, store, None, true, how, made, out, None).and(Err(e)),
            Err(e) => Err(e),
        };
    }
    let code = opoka_codegen_cranelift::object(module, name, store.map(|s| move || Box::new(Functions(s.clone())) as Box<dyn opoka_codegen_cranelift::Store>).as_ref().map(|s| s as _))?;
    let object = alone.filter(|_| code.assembly.is_none()).map_or_else(|| made.name(out, "opc.o"), Path::to_path_buf);
    std::fs::write(&object, &code.object).map_err(|e| format!("cannot write {}: {e}", object.display()))?;
    let mut objects = vec![object];
    if let Some(a) = &code.assembly {
        let text = made.write(out, "opc.s", a.text.as_bytes())?;
        let object = made.name(out, "opc.asm.o");
        Tools::of(module.target)?.assemble(&text, &object).map_err(|problems| {
            let shown = problems.iter().map(|(line, why)| format!("the assembler does not take this: {why}{}", line.and_then(|l| a.place(l)).map_or(String::new(), |p| format!("\n  at {p}"))));
            shown.collect::<Vec<_>>().join("\n")
        })?;
        objects.push(object);
    }
    Ok(objects)
}

/// Files next to what is made, which go when it is done.
struct Files(Vec<PathBuf>);

impl Files {
    fn name(&mut self, out: &Path, ending: &str) -> PathBuf {
        let mut name = out.file_name().unwrap_or_default().to_os_string();
        name.push(format!(".{ending}"));
        let path = out.with_file_name(name);
        self.0.push(path.clone());
        path
    }
    fn write(&mut self, out: &Path, ending: &str, bytes: &[u8]) -> Result<PathBuf, String> {
        let path = self.name(out, ending);
        std::fs::write(&path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        Ok(path)
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        for f in &self.0 {
            let _ = std::fs::remove_file(f);
        }
    }
}

/// The code of functions from earlier builds.
struct Functions(Store);

impl opoka_codegen_cranelift::Store for Functions {
    fn get(&self, key: &[u8]) -> Option<std::borrow::Cow<'_, [u8]>> {
        self.0.get(&opoka_query::store::key(&[b"code", key])).map(Into::into)
    }
    fn insert(&mut self, key: &[u8], value: Vec<u8>) {
        self.0.put(&opoka_query::store::key(&[b"code", key]), &value);
    }
}
