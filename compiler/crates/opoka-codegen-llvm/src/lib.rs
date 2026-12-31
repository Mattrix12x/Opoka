//! Machine code by way of LLVM. A module of LIR becomes LLVM IR in text, which Clang compiles. The two
//! are close to each other, so there is no other representation between them. Where they differ:
//!
//! - LIR has no `undef` or `poison`. No operation gets a flag such as `nsw` that could make some.
//! - Shifts count modulo the width, conversions from floats clamp, and comparisons give an `i8`.
//! - What LIR states as facts becomes attributes of parameters and ranges of loads.

mod function;
mod places;

use opoka_lir::{self as lir, Linkage, Module, Passing, Symbol, Type};
use opoka_target::{Arch, Feature, Features, Target};
use places::Places;
use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::Path;
use std::process::Command;

type Answer<T> = Result<T, String>;

/// A name as LLVM writes it. Characters that are not plain are written by their numbers.
fn name(n: &str) -> String {
    format!("\"{}\"", bytes(n.as_bytes()))
}
fn bytes(b: &[u8]) -> String {
    b.iter().map(|c| if matches!(c, b' '..=b'~') && !matches!(c, b'"' | b'\\') { (*c as char).to_string() } else { format!("\\{c:02X}") }).collect()
}

fn ty(t: Type) -> String {
    match t {
        Type::I8 => "i8".into(),
        Type::I16 => "i16".into(),
        Type::I32 => "i32".into(),
        Type::I64 => "i64".into(),
        Type::I128 => "i128".into(),
        Type::F32 => "float".into(),
        Type::F64 => "double".into(),
        Type::Ptr(0) => "ptr".into(),
        Type::Ptr(n) => format!("ptr addrspace({n})"),
        Type::Vector(l, n) => format!("<{n} x {}>", ty(l.of())),
    }
}
/// The type as part of the name of an intrinsic.
fn short(t: Type) -> String {
    match t {
        Type::F32 => "f32".into(),
        Type::F64 => "f64".into(),
        Type::Ptr(n) => format!("p{n}"),
        Type::Vector(l, n) => format!("v{n}{}", short(l.of())),
        t => ty(t),
    }
}

/// What a function gives: nothing, a value, or a structure of several.
fn results(s: &lir::Signature) -> String {
    match &s.results[..] {
        [] => "void".into(),
        [r] => ty(r.ty),
        more => format!("{{ {} }}", more.iter().map(|r| ty(r.ty)).collect::<Vec<_>>().join(", ")),
    }
}

/// The type of a variadic function, which a call of one has to say.
fn variadic(s: &lir::Signature) -> String {
    let Some(n) = s.named else { return String::new() };
    let named: String = s.params.iter().take(n as usize).map(|p| ty(p.ty) + ", ").collect();
    format!(" ({named}...)")
}

/// What the caller says about a parameter or a result of a function of C: how it travels.
fn of_c(p: &lir::Param) -> lir::Param {
    let passed = p.facts.passing != Passing::Value;
    let facts = lir::Facts { extend: p.facts.extend, ..lir::Facts::default() };
    lir::Param { ty: p.ty, facts: if passed { p.facts } else { facts } }
}

/// The attributes that say what is known about a parameter.
fn facts(p: &lir::Param, result: bool) -> String {
    let f = &p.facts;
    let mut out = String::from(" noundef");
    match f.passing {
        Passing::Value => {}
        Passing::Copy => return format!(" noundef byval([{} x i8]) align {}", f.bytes, f.align),
        Passing::Result => return format!(" noalias sret([{} x i8]) align {}", f.bytes, f.align),
    }
    if p.ty.is_ptr() {
        for (is, text) in [(f.no_alias && !result, " noalias"), (f.read_only && !result, " readonly"), (f.non_null, " nonnull")] {
            if is {
                out.push_str(text);
            }
        }
        if f.align > 1 {
            let _ = write!(out, " align {}", f.align);
        }
        if f.bytes > 0 {
            let _ = write!(out, " dereferenceable({})", f.bytes);
        }
    }
    match f.extend {
        lir::Extend::No => {}
        lir::Extend::Zero => out.push_str(" zeroext"),
        lir::Extend::Sign => out.push_str(" signext"),
    }
    out
}

struct Unit<'m> {
    m: &'m Module,
    /// Declarations of intrinsics that are used.
    needed: BTreeSet<String>,
    places: Places,
    arch: Arch,
    /// What only assembly refers to. LLVM does not see that.
    named: BTreeSet<String>,
    /// What Clang tells about the processor. Each function repeats it, or it would not be true for one that needs
    /// something more.
    told: &'m str,
}

/// A module as LLVM IR. `name` says what was compiled, for debuggers, and `cpu` for which processor.
pub fn text(m: &Module, name: &str, cpu: Option<&Cpu>) -> Answer<String> {
    if let Some(first) = lir::verify(m).first() {
        return Err(format!("this LIR is not valid: {first}"));
    }
    let mut unit = Unit { m, needed: BTreeSet::new(), places: Places::new(m, name), arch: m.target.arch, named: BTreeSet::new(), told: cpu.map_or("", |c| &c.told) };
    // Without this, the name of a file that is only there for a moment would be part of the result.
    let mut out = format!("source_filename = {}\ntarget triple = \"{}\"\n", self::name(name), m.target.triple);
    for d in &m.data {
        data(&mut out, m, d);
    }
    for f in &m.functions {
        if f.is_defined() {
            function::define(&mut unit, f, &mut out).map_err(|e| format!("{e}\n  in `{}`", if f.shown.is_empty() { &f.name } else { &f.shown }))?;
        } else {
            let result = f.signature.results.first().filter(|_| f.signature.results.len() == 1).map_or(String::new(), |r| facts(r, true));
            let mut params: Vec<String> = f.signature.params.iter().map(|p| format!("{}{}", ty(p.ty), facts(p, false))).collect();
            params.extend(f.signature.named.map(|_| "...".into()));
            let _ = writeln!(out, "declare {}{result} {} @{}({}){}", near(m.target), results(&f.signature), self::name(&f.name), params.join(", "), if f.attributes.never_returns { " noreturn nounwind" } else { " nounwind" });
        }
    }
    unit.needed.iter().for_each(|d| out.push_str(&format!("declare {d}\n")));
    // What has a section of its own stays in the program, and what assembly names in the object file.
    let kept = m.functions.iter().filter(|f| f.attributes.section.is_some()).map(|f| self::name(&f.name));
    let kept: Vec<String> = kept.chain(m.data.iter().filter(|d| d.section.is_some()).map(|d| self::name(&d.name))).collect();
    let named: Vec<String> = unit.named.iter().map(|n| self::name(n)).filter(|n| !kept.contains(n)).collect();
    for (list, all) in [("llvm.used", kept), ("llvm.compiler.used", named)] {
        if !all.is_empty() {
            let all: Vec<String> = all.iter().map(|n| format!("ptr @{n}")).collect();
            let _ = writeln!(out, "@{list} = appending global [{} x ptr] [{}], section \"llvm.metadata\"", all.len(), all.join(", "));
        }
    }
    out.push_str(&unit.places.finish());
    Ok(out)
}

/// Data: bytes, with addresses between them.
fn data(out: &mut String, m: &Module, d: &lir::Data) {
    let kind = if d.writable { "global" } else { "constant" };
    if d.linkage == Linkage::Import {
        let _ = writeln!(out, "@{} = external {}{kind} i8", name(&d.name), near(m.target));
        return;
    }
    let mut pieces: Vec<(String, String)> = Vec::new();
    let mut plain = |from: usize, to: usize| {
        // Long runs of zeros are only counted.
        let mut at = from;
        while at < to {
            let zeros = d.bytes[at..to].iter().take_while(|b| **b == 0).count();
            if zeros >= 32 || at + zeros == to && zeros > 0 {
                pieces.push((format!("[{zeros} x i8]"), "zeroinitializer".into()));
                at += zeros;
                continue;
            }
            let mut end = at + zeros;
            while end < to && !d.bytes[end..to.min(end + 32)].iter().all(|b| *b == 0) {
                end += 1;
            }
            pieces.push((format!("[{} x i8]", end - at), format!("c\"{}\"", bytes(&d.bytes[at..end]))));
            at = end;
        }
        std::mem::take(&mut pieces)
    };
    let mut addresses = d.addresses.clone();
    addresses.sort_by_key(|a| a.0);
    let (mut all, mut at) = (Vec::new(), 0);
    for (offset, symbol) in addresses {
        all.extend(plain(at, offset as usize));
        let to = match symbol {
            Symbol::Func(f) => format!("@{}", name(&m.functions[f.index()].name)),
            Symbol::Data(e, 0) => format!("@{}", name(&m.data[e.index()].name)),
            Symbol::Data(e, k) => format!("getelementptr (i8, ptr @{}, i64 {k})", name(&m.data[e.index()].name)),
        };
        all.push(("ptr".into(), to));
        at = offset as usize + 8;
    }
    all.extend(plain(at, d.bytes.len()));
    let types: Vec<&str> = all.iter().map(|p| p.0.as_str()).collect();
    let values: Vec<String> = all.iter().map(|p| format!("{} {}", p.0, p.1)).collect();
    // A program that loads this one as a library can have the only copy of what it exports.
    let linkage = if d.linkage.is_exported() && m.target.hosted() { linkage(d.linkage).trim_end_matches("dso_local") } else { linkage(d.linkage) };
    let section = d.section.as_ref().map_or(String::new(), |s| format!(", section {}", name(s)));
    let _ = writeln!(out, "@{} = {linkage} {kind} <{{ {} }}> <{{ {} }}>{section}, align {}", name(&d.name), types.join(", "), values.join(", "), d.align.max(1));
}

fn linkage(l: Linkage) -> &'static str {
    match l {
        Linkage::Export => "dso_local",
        Linkage::Weak => "weak dso_local",
        Linkage::Hidden => "hidden",
        Linkage::Local | Linkage::Import => "internal",
    }
}

/// What the processor has for a function, and what it may not use there, as LLVM writes it.
fn features(m: &Module, told: &str, own: &Features) -> String {
    let mut all = m.features.clone();
    all.extend(own);
    let of = |name| Feature::named(m.target.arch, name).expect("only known ones are in the list");
    let has = all.iter().map(|name| format!("+{}", of(name).llvm));
    // The registers for floats and vectors are not for a kernel. Whatever runs WebAssembly with 64-bit addresses has
    // everything that is older.
    let always: &[&str] = match m.target.arch {
        Arch::Wasm64 => &["+bulk-memory", "+mutable-globals", "+nontrapping-fptoint", "+sign-ext", "+simd128"],
        _ if !m.target.kernel => &[],
        Arch::X86_64 => &["-x87", "-mmx", "-sse", "-sse2", "+soft-float"],
        Arch::Aarch64 => &["-fp-armv8", "-neon"],
    };
    let strict = m.target.aligns().then_some("+strict-align");
    let told = Some(told).filter(|t| !t.is_empty());
    told.map(String::from).into_iter().chain(has).chain(always.iter().copied().chain(strict).map(String::from)).collect::<Vec<_>>().join(",")
}

/// Without a system, nothing loads libraries: whatever a program refers to is linked into it, and no table
/// of addresses is needed.
fn near(t: &Target) -> &'static str {
    if t.hosted() { "" } else { "dso_local " }
}

/// The program that compiles LLVM IR: what the environment variable `OPC_CLANG` names, or `clang`.
pub fn compiler() -> String {
    std::env::var("OPC_CLANG").ok().filter(|c| !c.is_empty()).unwrap_or("clang".into())
}

/// Whether there is a Clang that takes LLVM IR as it is written here. The answer is what it says about itself.
pub fn available() -> Result<String, String> {
    let clang = compiler();
    let done = Command::new(&clang).arg("--version").output().map_err(|e| format!("`{clang}` cannot be run: {e}"))?;
    let said = String::from_utf8_lossy(&done.stdout);
    let version: Option<u32> = said.split("version ").nth(1).and_then(|v| v.split('.').next()).and_then(|v| v.parse().ok());
    match version {
        Some(v) if v >= 16 => Ok(said.into_owned()),
        Some(v) => Err(format!("`{clang}` has the version {v}, and 16 is needed")),
        None => Err(format!("`{clang}` does not say its version")),
    }
}

/// A processor that Clang knows by its name, or `native` for the one that this runs on.
#[derive(Clone, PartialEq, Debug)]
pub struct Cpu {
    pub name: String,
    /// What it has, as far as programs can ask for it. For a kernel, only what needs no vectors.
    pub features: Features,
    /// What Clang tells LLVM about it besides its name, such as `-avx512f` for a machine that hides something.
    told: String,
}

/// How Clang is told about a processor.
fn option(target: &Target, name: &str) -> String {
    format!("{}={name}", if target.arch == Arch::X86_64 { "-march" } else { "-mcpu" })
}

/// Asks Clang what a processor has. It defines a macro for each of its features in C.
pub fn cpu(target: &Target, name: &str) -> Answer<Cpu> {
    let clang = compiler();
    let ask = |more: &[&str]| -> Answer<String> {
        let mut c = Command::new(&clang);
        c.arg(format!("--target={}", target.triple)).arg(option(target, name)).args(more).args(["-x", "c", "-"]).stdin(std::process::Stdio::null());
        let done = c.output().map_err(|e| format!("only Clang knows processors by their names, and `{clang}` cannot be run: {e}"))?;
        let said = String::from_utf8_lossy(&done.stderr);
        if !done.status.success() {
            return Err(format!("`{clang}` knows no processor `{name}` for {target}:\n{}", said.trim_end()));
        }
        Ok(format!("{}{said}", String::from_utf8_lossy(&done.stdout)))
    };
    let macros = ask(&["-dM", "-E"])?;
    let defined: BTreeSet<&str> = macros.lines().filter_map(|l| l.strip_prefix("#define ")?.split(' ').next()).collect();
    let mut features = Features::default();
    for f in opoka_target::FEATURES.iter().filter(|f| f.arch == target.arch && defined.contains(f.defines)) {
        // What code for this target cannot use is not an error here: nobody has asked for it.
        let _ = features.add(target, f.name);
    }
    // With `-###`, Clang says how it would call itself: `"-target-feature" "+avx2"`.
    let call = ask(&["-###", "-c"])?;
    let words: Vec<&str> = call.split('"').filter(|w| !w.trim().is_empty()).collect();
    let told: Vec<&str> = words.windows(2).filter(|w| w[0] == "-target-feature").map(|w| w[1]).collect();
    Ok(Cpu { name: name.into(), features, told: told.join(",") })
}

/// Makes an object file of LLVM IR for a target, and for one of its processors if that is said.
pub fn compile(text: &Path, out: &Path, target: &Target, cpu: Option<&Cpu>) -> Answer<()> {
    let clang = compiler();
    let run = |more: &[&str]| {
        let mut c = Command::new(&clang);
        c.arg(format!("--target={}", target.triple));
        // Code without a system can stand anywhere too, but it finds everything without a table of addresses,
        // and no C library takes over what looks like one of its functions.
        c.args(if target.is_guest() || target.is_windows() { &["-ffreestanding"][..] } else if target.hosted() { &["-fPIC"][..] } else { &["-fPIE", "-ffreestanding"] });
        c.args(["-c", "-x", "ir", "-O3", "-ffunction-sections", "-fdata-sections", "-Wno-override-module"]).args(more).args(cpu.map(|c| option(target, &c.name))).arg("-o").arg(out).arg(text);
        let done = c.output().map_err(|e| format!("cannot run `{clang}`: {e}"))?;
        if done.status.success() { Ok(()) } else { Err(format!("`{clang}` failed:\n{}", String::from_utf8_lossy(&done.stderr).trim_end())) }
    };
    // Before a loop with vectors, LLVM tests whether pointers overlap, for all rounds of the loop around
    // it at once. That one often has checks of its own, and then its length is only guessed: the test
    // fails, and the vectors are never used. Another version of LLVM may not have this switch.
    run(&["-mllvm", "-hoist-runtime-checks=false"]).or_else(|e| if e.contains("Unknown command line argument") { run(&[]) } else { Err(e) })
}
