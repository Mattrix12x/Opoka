//! Linking, assembling and running. Object files become an executable through a C compiler, which knows
//! where the C library is and which assembler and linker to use (TD-016). For another machine than this
//! one, it is a compiler for that machine, and an emulator runs what it makes.

mod image;
mod names;
pub mod windows;

pub use image::Image;
pub use names::missing;

use opoka_target::{Arch, System, Target};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The programs of this system that make something for a target.
#[derive(Clone, PartialEq, Debug)]
pub struct Tools {
    /// A C compiler, and what it is told each time.
    cc: String,
    always: Vec<String>,
    /// Some of what is linked does not come from this compiler, so what the linker complains about need not be a
    /// mistake in it.
    pub mixed: bool,
    /// Where else libraries are.
    pub places: Vec<PathBuf>,
}

/// What an environment variable names, if it names something.
fn named(variable: &str) -> Option<Vec<String>> {
    let words: Vec<String> = std::env::var(variable).ok()?.split_whitespace().map(String::from).collect();
    (!words.is_empty()).then_some(words)
}

/// Whether there is a program with this name.
fn is_there(program: &str) -> bool {
    Command::new(program).arg("--version").output().is_ok_and(|o| o.status.success())
}

/// Whether what is made for this machine can be linked with what is made for a target.
fn at_home(target: &Target) -> bool {
    let host = Target::host();
    // Without a system, the files are those of Linux, and only the rest of the program is missing.
    *target == *host || target.arch == host.arch && host.system == System::Linux && target.system == System::None
}

impl Tools {
    /// The tools for a target: what `OPC_CC` names; at home what `CC` names, or `cc`; otherwise GNU's compiler
    /// for that machine, or a Clang with LLVM's linker.
    pub fn of(target: &Target) -> Result<Tools, String> {
        let tools = |mut words: Vec<String>| Tools { cc: words.remove(0), always: words, mixed: false, places: Vec::new() };
        if let Some(words) = named("OPC_CC") {
            return Ok(tools(words));
        }
        if target.is_windows() {
            return Ok(tools(windows::tools(target)?));
        }
        // Clang starts LLVM's linker for WebAssembly by itself.
        if target.is_guest() {
            return Ok(tools(vec!["clang".into(), format!("--target={}", target.triple)]));
        }
        if at_home(target) {
            return Ok(tools(named("CC").unwrap_or_else(|| vec!["cc".into()])));
        }
        let gnu = format!("{}-linux-gnu-gcc", target.arch);
        if is_there(&gnu) {
            return Ok(tools(vec![gnu]));
        }
        if is_there("clang") && is_there("ld.lld") {
            return Ok(tools(vec!["clang".into(), format!("--target={}", target.triple), "-fuse-ld=lld".into()]));
        }
        Err(format!("linking for {target} needs a C compiler for that machine: `{gnu}`, a `clang` with `ld.lld`, or what the environment variable OPC_CC names"))
    }

    /// The C compiler, ready for more arguments.
    pub fn command(&self) -> Command {
        let mut c = Command::new(&self.cc);
        c.args(&self.always);
        c
    }

    /// Links object files into an executable, together with the C library and what `libraries` names.
    pub fn executable(&self, objects: &[&Path], libraries: &[String], out: &Path) -> Result<(), String> {
        let mut c = self.command();
        // The same inputs give the same bytes: no build identifier made of anything else.
        c.args(objects).arg("-o").arg(out).args(["-Wl,--build-id=none", "-Wl,--gc-sections", "-Wl,--warn-textrel"]);
        self.with_libraries(&mut c, libraries);
        self.link(c)
    }

    fn with_libraries(&self, c: &mut Command, libraries: &[String]) {
        for p in &self.places {
            c.arg("-L").arg(p);
        }
        c.args(libraries.iter().map(|l| format!("-l{l}")));
    }

    /// Makes a library that programs load. It shows only what its parts export for others, and its own calls stay in
    /// it, whatever a program that loads it has under the same names. For data that is not so: a program can have the
    /// only copy, and the library uses that one.
    pub fn shared(&self, objects: &[&Path], libraries: &[String], out: &Path) -> Result<(), String> {
        let mut c = self.command();
        c.args(["-shared", "-Wl,-Bsymbolic-functions"]).args(objects).arg("-o").arg(out).args(["-Wl,--build-id=none", "-Wl,--gc-sections", "-Wl,--warn-textrel"]);
        self.with_libraries(&mut c, libraries);
        self.link(c)
    }

    /// Makes a library that is linked into programs.
    pub fn archive(&self, objects: &[&Path], out: &Path) -> Result<(), String> {
        // Without its own parts in it, it would keep what an earlier build has left there.
        let _ = std::fs::remove_file(out);
        // The compiler knows which one belongs to it.
        let ar = self.command().arg(if self.is_guest() { "-print-prog-name=llvm-ar" } else { "-print-prog-name=ar" }).output().map_err(|e| format!("cannot run `{}`: {e}", self.cc))?;
        let ar = String::from_utf8_lossy(&ar.stdout).trim().to_string();
        // `D` leaves out times and users, so that the same inputs give the same bytes.
        let mut c = Command::new(&ar);
        c.arg("rcsD").arg(out).args(objects);
        self.link(c)
    }

    fn is_guest(&self) -> bool {
        self.always.iter().any(|a| a.starts_with("--target=wasm"))
    }

    /// Makes a module of WebAssembly. The host can call what `exports` names, and is asked for every function that is
    /// declared and not there. A stack that grows too large leaves the memory, and that ends the program: nothing lies
    /// below it.
    pub fn module(&self, objects: &[&Path], exports: &[&str], stack: u64, out: &Path) -> Result<(), String> {
        let mut c = self.command();
        c.args(["-nostdlib", "-Wl,--no-entry", "-Wl,--gc-sections", "-Wl,--stack-first", "-Wl,--import-undefined"]).arg(format!("-Wl,-z,stack-size={stack}"));
        c.args(exports.iter().map(|e| format!("-Wl,--export={e}"))).arg("-o").arg(out).args(objects);
        self.link(c)
    }

    /// Makes a program that needs no system. `script` says what lies where.
    pub fn image(&self, objects: &[&Path], script: &Path, out: &Path) -> Result<(), String> {
        let mut c = self.command();
        c.args(["-nostdlib", "-static", "-o"]).arg(out).args(objects).arg("-T").arg(script);
        c.args(["-Wl,--build-id=none", "-Wl,--gc-sections", "-Wl,-z,max-page-size=4096", "-Wl,-z,noexecstack", "-Wl,--orphan-handling=place"]);
        self.link(c)
    }

    /// Makes one object file of several.
    pub fn join(&self, objects: &[&Path], out: &Path) -> Result<(), String> {
        let mut c = self.command();
        c.args(["-r", "-nostdlib", "-o"]).arg(out).args(objects);
        self.link(c)
    }

    fn link(&self, mut c: Command) -> Result<(), String> {
        let cc = &c.get_program().to_string_lossy().into_owned();
        let done = c.output().map_err(|e| format!("cannot run the linker `{cc}`: {e}"))?;
        let said = String::from_utf8_lossy(&done.stderr);
        match (done.status.success(), said.trim_end()) {
            (true, "") => Ok(()),
            (true, said) if self.mixed => {
                eprintln!("{said}");
                Ok(())
            }
            // It is about the compiler's own output, so it is a fault of the compiler.
            (true, said) => Err(format!("the linker `{cc}` complains:\n{said}")),
            (false, said) => match &unknown(said)[..] {
                [] => Err(format!("the linker `{cc}` failed:\n{said}")),
                names => {
                    let names: Vec<String> = names.iter().take(8).map(|n| format!("`{n}`")).collect();
                    let hint = "`-l NAME` links a library of the system, and object files, libraries and assembly can be given like source files";
                    Err(format!("nothing that is linked has {}; {hint}\n{said}", names.join(", ")))
                }
            },
        }
    }

    /// Makes an object file of a text in the assembler's language. What it does not take is said by the
    /// line of the text and why, or without a line if it is about something else.
    pub fn assemble(&self, text: &Path, out: &Path) -> Result<(), Vec<(Option<usize>, String)>> {
        // Instructions on the stack are for those who ask for them, and not for each text that says nothing of it.
        let done = self.command().args(["-c", "-Wa,--noexecstack", "-x", "assembler", "-o"]).arg(out).arg(text).output();
        let done = done.map_err(|e| vec![(None, format!("cannot run the assembler `{}`: {e}", self.cc))])?;
        if done.status.success() {
            return Ok(());
        }
        // `FILE:LINE: Error: WHY`, as GNU's assembler and LLVM's write it.
        let shown = text.display().to_string();
        let said = String::from_utf8_lossy(&done.stderr);
        let about = |l: &str| {
            let (line, why) = l.strip_prefix(&shown)?.strip_prefix(':')?.split_once(": ")?;
            let line = line.split(':').next()?.parse().ok()?;
            let why = why.trim_start().trim_start_matches("Error: ").trim_start_matches("error: ");
            Some((Some(line), why.to_string()))
        };
        let list: Vec<_> = said.lines().filter_map(about).collect();
        Err(if list.is_empty() { vec![(None, said.trim_end().to_string())] } else { list })
    }
}

/// The names that the linker has not found anywhere, as GNU's linker and LLVM's say it.
fn unknown(said: &str) -> Vec<&str> {
    let mut names = Vec::new();
    for line in said.lines() {
        let name = line.split_once("undefined reference to `").map(|x| x.1.trim_end_matches('\'')).or_else(|| line.split_once("undefined symbol: ").map(|x| x.1));
        if let Some(n) = name.filter(|n| !names.contains(n)) {
            names.push(n);
        }
    }
    names
}

/// What runs a program for a target on this machine. It is the program itself at home, and otherwise what
/// `OPC_RUNNER` names, or QEMU for a program that uses Linux.
pub fn runner(target: &Target, program: &Path) -> Result<Command, String> {
    let with = |words: Vec<String>| {
        let mut c = Command::new(&words[0]);
        c.args(&words[1..]).arg(program);
        c
    };
    if let Some(words) = named("OPC_RUNNER") {
        return Ok(with(words));
    }
    if *target == *Target::host() {
        return Ok(Command::new(program));
    }
    if target.is_windows() && is_there("wine") {
        let mut c = with(vec!["wine".into()]);
        // Otherwise it tells about itself on standard error.
        if std::env::var_os("WINEDEBUG").is_none() {
            c.env("WINEDEBUG", "-all");
        }
        return Ok(c);
    }
    let emulator = format!("qemu-{}", target.arch);
    if target.system == System::Linux && is_there(&emulator) {
        // Where the C library for that machine is, unless the emulator has been told already.
        let library = match target.arch {
            Arch::X86_64 => "/usr/x86_64-linux-gnu",
            Arch::Aarch64 => "/usr/aarch64-linux-gnu",
            Arch::Wasm64 => "",
        };
        let there = std::env::var_os("QEMU_LD_PREFIX").is_none() && Path::new(library).exists();
        let words = if there { vec![emulator, "-L".into(), library.into()] } else { vec![emulator] };
        return Ok(with(words));
    }
    Err(format!("this machine cannot run programs for {target}{}", match target.system {
        _ if target.is_guest() => "; the environment variable OPC_RUNNER can name what loads them, such as a script for Node".into(),
        System::Windows => " without `wine`; the environment variable OPC_RUNNER can name what starts them".into(),
        System::Linux => format!(" without `{emulator}`; the environment variable OPC_RUNNER can name another emulator"),
        _ => "; the environment variable OPC_RUNNER can name an emulator, such as `qemu-system-aarch64 -M virt -cpu cortex-a57 -nographic -kernel`".into(),
    }))
}
