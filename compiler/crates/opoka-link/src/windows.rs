//! Programs for Windows. Its linker needs a library for each DLL that says what is in it. Those come with Microsoft's tools,
//! which few machines have, but the DLLs themselves are on every machine with Windows, and Wine has its own. So this looks
//! into them for the names that a program uses, and writes a library with exactly those.

use crate::{is_there, named, names, Tools};
use opoka_target::Target;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

/// What every program can use without asking for it: what `std.windows` needs.
const ALWAYS: [&str; 4] = ["kernel32", "kernelbase", "bcrypt", "ws2_32"];

/// Where Wine has its DLLs on Linux.
const WINE: [&str; 5] = ["/usr/lib/x86_64-linux-gnu/wine/x86_64-windows", "/usr/lib/wine/x86_64-windows", "/usr/lib64/wine/x86_64-windows", "/opt/wine-stable/lib64/wine/x86_64-windows", "/opt/wine-devel/lib64/wine/x86_64-windows"];

/// How a program is linked for Windows.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    /// A program that has a console, or gets one.
    Console,
    /// A program that has windows only.
    Window,
    /// A library that programs load.
    Shared,
}

/// Where DLLs are: what `OPC_DLLS` names, the directory of the system, or Wine's.
fn places() -> Vec<PathBuf> {
    if let Some(list) = std::env::var_os("OPC_DLLS").filter(|v| !v.is_empty()) {
        return std::env::split_paths(&list).collect();
    }
    if let Some(root) = std::env::var_os("SystemRoot").filter(|_| cfg!(windows)) {
        return vec![Path::new(&root).join("System32")];
    }
    WINE.iter().map(PathBuf::from).filter(|p| p.is_dir()).collect()
}

/// The linker: what `OPC_LLD` names, or `lld-link`, which comes with LLVM.
fn linker() -> Vec<String> {
    named("OPC_LLD").unwrap_or_else(|| vec!["lld-link".into()])
}

/// The names that a DLL has for others.
pub fn exports(dll: &[u8]) -> Option<BTreeSet<String>> {
    let number = |at: usize, size: usize| -> Option<usize> { Some(dll.get(at..at.checked_add(size)?)?.iter().rev().fold(0, |n, b| n << 8 | *b as usize)) };
    let head = number(0x3c, 4)?;
    if !dll.starts_with(b"MZ") || dll.get(head..head + 4)? != b"PE\0\0" {
        return None;
    }
    let (sections, options) = (number(head + 6, 2)?, number(head + 20, 2)?);
    // Only programs of 64 bits have this number there.
    if number(head + 24, 2)? != 0x20b {
        return None;
    }
    let table = head + 24 + options;
    // Where something is in the file that has an address when the DLL is loaded.
    let place = |address: usize| (0..sections).find_map(|i| {
        let s = table + 40 * i;
        let (size, start, there, from) = (number(s + 8, 4)?, number(s + 12, 4)?, number(s + 16, 4)?, number(s + 20, 4)?);
        (address >= start && address < start + size.max(there)).then(|| from + address - start)
    });
    let list = number(head + 24 + 112, 4)?;
    if list == 0 {
        return Some(BTreeSet::new());
    }
    let list = place(list)?;
    let (count, texts) = (number(list + 24, 4)?, place(number(list + 32, 4)?)?);
    (0..count).map(|i| {
        let text = dll.get(place(number(texts + 4 * i, 4)?)?..)?;
        let end = text.iter().position(|b| *b == 0)?;
        Some(String::from_utf8_lossy(&text[..end]).into_owned())
    }).collect()
}

/// Links object files into a program or a library. `libraries` are DLLs by their names, such as `user32`, and `exports` what a library
/// has for others. `made` gives names for files that are only there meanwhile.
pub fn link(tools: &Tools, objects: &[&Path], libraries: &[String], shown: &[&str], kind: Kind, stack: u64, out: &Path, made: &mut dyn FnMut(&str) -> PathBuf) -> Result<(), String> {
    let mut wanted = names::missing(objects)?;
    for name in names::defined(objects)? {
        wanted.remove(&name);
    }
    let places = places();
    let mut more: Vec<PathBuf> = Vec::new();
    let own: Vec<&str> = libraries.iter().map(String::as_str).filter(|l| *l != "m").collect();
    for (i, name) in own.iter().copied().chain(ALWAYS).enumerate() {
        // Somebody can have a real library for it.
        if let Some(lib) = tools.places.iter().map(|p| p.join(format!("{name}.lib"))).find(|p| p.is_file()) {
            more.push(lib);
            continue;
        }
        let Some(bytes) = places.iter().chain(&tools.places).find_map(|p| std::fs::read(p.join(format!("{name}.dll"))).ok()) else {
            return Err(format!("linking for Windows looks into `{name}.dll`, and it is not in {}; the environment variable OPC_DLLS says where the DLLs of Windows or of Wine are", if places.is_empty() { "any known place".into() } else { places.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ") }));
        };
        let has = exports(&bytes).ok_or_else(|| format!("`{name}.dll` is no DLL for 64-bit processors"))?;
        let used: Vec<String> = wanted.iter().filter(|n| has.contains(*n)).cloned().collect();
        if used.is_empty() {
            continue;
        }
        wanted.retain(|n| !used.contains(n));
        // Waiting at an address belongs to a set of functions with a name of its own, whatever DLL has them.
        let shown = if name == "kernelbase" && used.iter().all(|n| ["WaitOnAddress", "WakeByAddressAll", "WakeByAddressSingle"].contains(&n.as_str())) { "api-ms-win-core-synch-l1-2-0" } else { name };
        let (list, lib) = (made(&format!("opc.{i}.def")), made(&format!("opc.{i}.lib")));
        std::fs::write(&list, format!("LIBRARY \"{shown}.dll\"\nEXPORTS\n{}", used.iter().map(|n| format!("    {n}\n")).collect::<String>())).map_err(|e| format!("cannot write {}: {e}", list.display()))?;
        let mut c = command();
        c.args(["/lib", "/machine:x64"]).arg(joined("/def:", &list)).arg(joined("/out:", &lib));
        tools.link(c)?;
        more.push(lib);
    }
    let mut c = command();
    c.args(["/nodefaultlib", "/opt:ref", "/brepro", "/debug:none", "/incremental:no", "/machine:x64"]).arg(joined("/out:", out)).arg(format!("/stack:{stack}"));
    match kind {
        Kind::Console => drop(c.args(["/entry:opoka_start", "/subsystem:console"])),
        Kind::Window => drop(c.args(["/entry:opoka_start", "/subsystem:windows"])),
        Kind::Shared => {
            c.args(["/dll", "/noentry", "/subsystem:windows"]).args(shown.iter().map(|e| format!("/export:{e}")));
            // It writes a library for those who link with this one.
            c.arg(joined("/implib:", &made("opc.shown.lib")));
        }
    }
    c.args(objects).args(&more);
    tools.link(c)
}

/// Makes a library that is linked into programs.
pub fn archive(tools: &Tools, objects: &[&Path], out: &Path) -> Result<(), String> {
    let mut c = command();
    c.args(["/lib", "/machine:x64"]).arg(joined("/out:", out)).args(objects);
    tools.link(c)
}

fn joined(option: &str, path: &Path) -> std::ffi::OsString {
    let mut out = std::ffi::OsString::from(option);
    out.push(path);
    out
}

fn command() -> Command {
    let words = linker();
    let mut c = Command::new(&words[0]);
    c.args(&words[1..]);
    c
}

/// The tools for Windows. Clang takes the assembly.
pub fn tools(target: &Target) -> Result<Vec<String>, String> {
    let program = &linker()[0];
    if !is_there(program) {
        return Err(format!("linking for {target} needs LLVM's linker for Windows, and `{program}` cannot be run; it comes with LLVM, and the environment variable OPC_LLD can name another one"));
    }
    Ok(vec!["clang".into(), format!("--target={}", target.triple)])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever is in a file, reading it ends with an answer.
    #[test]
    fn dlls_are_read() {
        let Some(place) = places().into_iter().find(|p| p.join("bcrypt.dll").is_file()) else {
            println!("there is no DLL to look into");
            return;
        };
        let dll = std::fs::read(place.join("bcrypt.dll")).unwrap();
        let names = exports(&dll).unwrap();
        assert!(names.contains("BCryptGenRandom") && !names.contains("CreateFileW"));
        assert!(exports(&dll[..200]).is_none() && exports(b"MZ").is_none() && exports(b"\x7fELF").is_none());
        for i in (0..0x400).step_by(3) {
            let mut other = dll.clone();
            other[i] ^= 0xff;
            let _ = exports(&other);
        }
    }
}
