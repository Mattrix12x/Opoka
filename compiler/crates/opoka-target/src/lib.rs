//! The machines that programs are made for. What the compiler has to know about one of them is here,
//! and nowhere else: the other crates ask, and never name a machine themselves unless they do something
//! for one kind of processor only.

mod work;

pub use work::together;
mod features;
pub mod package;

pub use package::{package_of, File, Package, Packages};
pub use features::{Feature, Features, FEATURES};

use std::fmt;

/// A kind of processor.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Arch {
    X86_64,
    Aarch64,
    /// WebAssembly with 64-bit addresses: what browsers run besides JavaScript. It has no registers, no assembly here
    /// and no interrupts.
    Wasm64,
}

impl Arch {
    /// Its name in programs, as in `@cfg(arch("aarch64"))`.
    pub fn name(self) -> &'static str {
        match self {
            Arch::X86_64 => "x86_64",
            Arch::Aarch64 => "aarch64",
            Arch::Wasm64 => "wasm64",
        }
    }
}

impl fmt::Display for Arch {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// What runs programs.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum System {
    /// Nothing: no operating system and no C library.
    None,
    Linux,
    Macos,
    Windows,
}

impl System {
    /// Its name in programs, as in `@cfg(os("none"))`.
    pub fn name(self) -> &'static str {
        match self {
            System::None => "none",
            System::Linux => "linux",
            System::Macos => "macos",
            System::Windows => "windows",
        }
    }
}

/// A machine that programs are made for.
#[derive(PartialEq, Eq, Debug)]
pub struct Target {
    pub name: &'static str,
    pub arch: Arch,
    pub system: System,
    /// The code becomes part of a kernel. Its registers for floats and vectors belong to the programs that the
    /// kernel runs, and it leaves them alone.
    pub kernel: bool,
    /// What LLVM and Cranelift call it.
    pub triple: &'static str,
}

const fn target(name: &'static str, arch: Arch, system: System, triple: &'static str) -> Target {
    Target { name, arch, system, kernel: false, triple }
}
const fn kernel(name: &'static str, arch: Arch, triple: &'static str) -> Target {
    Target { name, arch, system: System::None, kernel: true, triple }
}

/// Every machine that the compiler knows.
pub static TARGETS: &[Target] = &[
    target("x86_64-linux", Arch::X86_64, System::Linux, "x86_64-unknown-linux-gnu"),
    target("aarch64-linux", Arch::Aarch64, System::Linux, "aarch64-unknown-linux-gnu"),
    target("x86_64-none", Arch::X86_64, System::None, "x86_64-unknown-none-elf"),
    target("aarch64-none", Arch::Aarch64, System::None, "aarch64-unknown-none-elf"),
    target("wasm64-none", Arch::Wasm64, System::None, "wasm64-unknown-unknown"),
    kernel("x86_64-kernel", Arch::X86_64, "x86_64-unknown-none-elf"),
    kernel("aarch64-kernel", Arch::Aarch64, "aarch64-unknown-none-elf"),
    target("x86_64-macos", Arch::X86_64, System::Macos, "x86_64-apple-darwin"),
    target("aarch64-macos", Arch::Aarch64, System::Macos, "aarch64-apple-darwin"),
    target("x86_64-windows", Arch::X86_64, System::Windows, "x86_64-pc-windows-msvc"),
    target("aarch64-windows", Arch::Aarch64, System::Windows, "aarch64-pc-windows-msvc"),
];

impl Target {
    pub fn named(name: &str) -> Option<&'static Target> {
        TARGETS.iter().find(|t| t.name == name)
    }
    /// The machine that the compiler runs on. On one that it does not know, it takes programs for Linux on
    /// x86-64, which it can check and interpret there.
    pub fn host() -> &'static Target {
        let (arch, system) = (std::env::consts::ARCH, std::env::consts::OS);
        TARGETS.iter().find(|t| t.arch.name() == arch && t.system.name() == system).unwrap_or(&TARGETS[0])
    }
    /// Whether an operating system and its C library are there.
    pub fn hosted(&self) -> bool {
        self.system != System::None
    }
    /// Whether this compiler makes machine code for it. For the others, it checks and interprets programs.
    pub fn has_code(&self) -> bool {
        matches!(self.system, System::Linux | System::None) || self.is_windows()
    }
    /// Whether it is Windows on a processor that this compiler makes code for there. The library brings what it needs of a C library
    /// itself (`std.windows`), so a program needs only what is on every such machine. Only LLVM makes code for it.
    pub fn is_windows(&self) -> bool {
        self.system == System::Windows && self.arch == Arch::X86_64
    }
    /// Whether a page in a browser, or another host, loads what is made for it, and gives it the functions that it asks
    /// for. Only LLVM makes code for such a machine.
    pub fn is_guest(&self) -> bool {
        self.arch == Arch::Wasm64
    }
    /// Whether C code widens numbers of 8 and 16 bits to 32 before it hands them over. On ARM, whoever gets
    /// such a number has to do that, except on Apple's systems, and so it is on Windows.
    pub fn widens_arguments(&self) -> bool {
        (self.arch != Arch::Aarch64 || self.system == System::Macos) && self.system != System::Windows
    }
    /// Whether every access to memory needs an address that is a multiple of its size. ARM's processors ask for
    /// that until something has switched on their tables of pages.
    pub fn aligns(&self) -> bool {
        self.arch == Arch::Aarch64 && self.system == System::None
    }
    /// How many bits an address has, and `usize`.
    pub fn pointer_width(&self) -> u32 {
        64
    }
}

impl Default for &'static Target {
    fn default() -> Self {
        Target::host()
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.name)
    }
}

/// What a program is built for: the machine, what its processor has beyond the usual, and whether the tests
/// belong to the program (CMP-7).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Build {
    pub target: &'static Target,
    pub features: Features,
    pub test: bool,
    /// What the manifests of its packages say, if there are any.
    pub packages: Packages,
    /// The package whose code is looked at, if that has a manifest.
    pub here: Option<String>,
}

impl Build {
    pub fn new(target: &'static Target, test: bool) -> Build {
        Build { target, features: Features::default(), test, packages: Packages::default(), here: None }
    }
    /// For the machine that the compiler runs on.
    pub fn host(test: bool) -> Build {
        Build::new(Target::host(), test)
    }
    /// The same for the code of one module.
    pub fn of(&self, module: &str) -> Build {
        let name = package_of(module);
        let here = self.packages.get(name);
        Build { here: here.map(|_| name.to_string()), test: self.test && here.is_none_or(|p| p.root), ..self.clone() }
    }
    /// What the manifest of the package that is looked at says.
    pub fn package(&self) -> Option<&Package> {
        self.packages.get(self.here.as_deref()?)
    }
    /// The same, with or without the tests.
    pub fn with_tests(&self, test: bool) -> Build {
        Build { test, ..self.clone() }
    }
}

impl Default for Build {
    fn default() -> Build {
        Build::host(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_say_what_a_target_is() {
        for t in TARGETS {
            assert_eq!(t.name, format!("{}-{}", t.arch.name(), if t.kernel { "kernel" } else { t.system.name() }));
            assert!(t.triple.starts_with(t.arch.name()) && std::ptr::eq(Target::named(t.name).unwrap(), t));
        }
        assert!(Target::named("mips-linux").is_none());
        assert!(TARGETS.contains(Target::host()));
    }
}
