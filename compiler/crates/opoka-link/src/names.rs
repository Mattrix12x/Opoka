//! What an object file asks others for. The names that it uses and does not have are in its table of symbols, in
//! the format ELF or COFF, or, in WebAssembly, in its list of what it imports.

use std::collections::BTreeSet;
use std::path::Path;

/// The names that object files and libraries use and do not define themselves.
pub fn missing(files: &[&Path]) -> Result<BTreeSet<String>, String> {
    each(files, false)
}

/// The names that object files for Windows have for others.
pub fn defined(files: &[&Path]) -> Result<BTreeSet<String>, String> {
    each(files, true)
}

fn each(files: &[&Path], there: bool) -> Result<BTreeSet<String>, String> {
    let mut out = BTreeSet::new();
    for path in files {
        let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let parts = members(&bytes).ok_or_else(|| format!("{} is no library: its parts do not fit in it", path.display()))?;
        for part in parts {
            let read = match part {
                _ if part.starts_with(WASM) => imports(part, &mut out),
                _ if part.starts_with(COFF) => coff(part, there, &mut out),
                _ => symbols(part, &mut out),
            };
            read.ok_or_else(|| format!("{} is no object file for 64-bit processors", path.display()))?;
        }
    }
    Ok(out)
}

/// The object files in a library, or the file itself. Each one has a line of 60 bytes in front, with its size in
/// decimal digits, and begins at an even place.
fn members(bytes: &[u8]) -> Option<Vec<&[u8]>> {
    let Some(mut rest) = bytes.strip_prefix(b"!<arch>\n") else { return Some(vec![bytes]) };
    let mut out = Vec::new();
    while rest.len() >= 60 {
        let size: usize = std::str::from_utf8(&rest[48..58]).ok()?.trim_end().parse().ok()?;
        let part = rest.get(60..60 + size)?;
        // Besides object files, there are lists of names.
        if part.starts_with(b"\x7fELF") || part.starts_with(WASM) || part.starts_with(COFF) {
            out.push(part);
        }
        rest = rest.get(60 + size.next_multiple_of(2)..).unwrap_or_default();
    }
    Some(out)
}

/// How an object file for Windows on x86-64 begins.
const COFF: &[u8] = b"\x64\x86";

/// The names in the table of such a file: those that it has, or those that it only uses.
fn coff(bytes: &[u8], there: bool, out: &mut BTreeSet<String>) -> Option<()> {
    let number = |at: usize, size: usize| -> Option<usize> { Some(bytes.get(at..at.checked_add(size)?)?.iter().rev().fold(0, |n, b| n << 8 | *b as usize)) };
    let (table, count) = (number(8, 4)?, number(12, 4)?);
    let texts = table.checked_add(count.checked_mul(18)?)?;
    let mut i = 0;
    while i < count {
        let at = table + 18 * i;
        let (value, section, kind) = (number(at + 8, 4)?, number(at + 12, 2)?, number(at + 16, 1)?);
        // Kind 2 is seen by others. Without a section, a value is the size of something that is not there yet. Kind 105 is
        // used, and has something else in its place if nobody has it.
        if kind == 2 && (section != 0 || value != 0) == there {
            // A long name stands behind the table.
            let name = if number(at, 4)? == 0 { bytes.get(texts.checked_add(number(at + 4, 4)?)?..)? } else { bytes.get(at..at + 8)? };
            let end = name.iter().position(|b| *b == 0).unwrap_or(name.len().min(8));
            out.insert(String::from_utf8_lossy(&name[..end]).into_owned());
        }
        i += 1 + number(at + 17, 1)?;
    }
    Some(())
}

/// How each file of WebAssembly begins: its name, and version 1.
const WASM: &[u8] = b"\0asm\x01\0\0\0";

/// The functions that an object file of WebAssembly imports.
fn imports(bytes: &[u8], out: &mut BTreeSet<String>) -> Option<()> {
    /// A number in groups of 7 bits, the lowest first.
    fn number(rest: &mut &[u8]) -> Option<usize> {
        let mut n = 0u64;
        for i in 0..10 {
            let (b, more) = rest.split_first()?;
            *rest = more;
            n |= (*b as u64 & 0x7f).checked_shl(7 * i)?;
            if b & 0x80 == 0 {
                return n.try_into().ok();
            }
        }
        None
    }
    fn take<'a>(rest: &mut &'a [u8], size: usize) -> Option<&'a [u8]> {
        let (taken, more) = rest.split_at_checked(size)?;
        *rest = more;
        Some(taken)
    }
    fn bytes_of<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
        let size = number(rest)?;
        take(rest, size)
    }
    fn limits(rest: &mut &[u8]) -> Option<()> {
        let most = number(rest)? & 1 != 0;
        number(rest)?;
        if most {
            number(rest)?;
        }
        Some(())
    }
    let mut rest = bytes.get(WASM.len()..)?;
    while !rest.is_empty() {
        let kind = take(&mut rest, 1)?[0];
        let mut section = bytes_of(&mut rest)?;
        if kind != 2 {
            continue;
        }
        for _ in 0..number(&mut section)? {
            let (_, name) = (bytes_of(&mut section)?, bytes_of(&mut section)?);
            match take(&mut section, 1)?[0] {
                0 => {
                    number(&mut section)?;
                    out.insert(String::from_utf8_lossy(name).into_owned());
                }
                // A table has a type before its limits, and a global one before the byte that says whether it changes.
                1 => take(&mut section, 1).and_then(|_| limits(&mut section))?,
                2 => limits(&mut section)?,
                3 => drop(take(&mut section, 2)?),
                _ => return None,
            }
        }
    }
    Some(())
}

fn symbols(bytes: &[u8], out: &mut BTreeSet<String>) -> Option<()> {
    let number = |at: usize, size: usize| -> Option<usize> { Some(bytes.get(at..at.checked_add(size)?)?.iter().rev().fold(0, |n, b| n << 8 | *b as usize)) };
    // 64 bits, and the low byte first.
    if !bytes.starts_with(b"\x7fELF\x02\x01") {
        return None;
    }
    let (table, size, count) = (number(0x28, 8)?, number(0x3a, 2)?, number(0x3c, 2)?);
    let section = |i: usize| {
        let at = table.checked_add(i.checked_mul(size)?)?;
        // Its kind, where it is, how large it is, and the section with its texts.
        Some((number(at + 4, 4)?, number(at + 0x18, 8)?, number(at + 0x20, 8)?, number(at + 0x28, 4)?))
    };
    for i in 0..count {
        let (kind, at, bytes_of, texts) = section(i)?;
        if kind != 2 {
            continue;
        }
        let texts = section(texts)?.1;
        for symbol in (at..at.checked_add(bytes_of)?).step_by(24) {
            let (name, place) = (number(symbol, 4)?, number(symbol + 6, 2)?);
            if name != 0 && place == 0 {
                let text = bytes.get(texts.checked_add(name)?..)?;
                let end = text.iter().position(|b| *b == 0)?;
                out.insert(String::from_utf8_lossy(&text[..end]).into_owned());
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Tools;
    use opoka_target::Target;

    #[test]
    fn names_of_objects_and_libraries_are_found() {
        let dir = std::env::temp_dir().join(format!("opoka-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = |name: &str| dir.join(name);
        let Ok(tools) = Tools::of(Target::host()) else { return };
        for (name, text) in [("a", ".globl one\none: .quad two, three\n"), ("b", ".globl two\ntwo: .quad four, one\n")] {
            std::fs::write(path(name), text).unwrap();
            tools.assemble(&path(name), &path(&format!("{name}.o"))).unwrap();
        }
        let list = |files: &[&str]| missing(&files.iter().map(|f| path(f)).collect::<Vec<_>>().iter().map(|p| p.as_path()).collect::<Vec<_>>()).map(|n| n.into_iter().collect::<Vec<_>>().join(" "));
        assert_eq!(list(&["a.o"]).unwrap(), "three two");
        tools.archive(&[&path("a.o"), &path("b.o")], &path("ab.a")).unwrap();
        assert_eq!(list(&["ab.a"]).unwrap(), "four one three two");
        assert!(list(&["a"]).unwrap_err().ends_with("is no object file for 64-bit processors"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_of_webassembly_are_found() {
        let entry = |name: &str, rest: &[u8]| [&[3], b"env".as_slice(), &[name.len() as u8], name.as_bytes(), rest].concat();
        let list = [&[4u8][..], &entry("__linear_memory", &[2, 4, 0]), &entry("memcpy", &[0, 1]), &entry("__stack_pointer", &[3, 0x7e, 1]), &entry("now", &[0, 0x82, 0])].concat();
        let file = [WASM, &[1, 1, 0], &[2, list.len() as u8], &list].concat();
        let mut names = BTreeSet::new();
        imports(&file, &mut names).unwrap();
        assert_eq!(names.into_iter().collect::<Vec<_>>(), ["memcpy", "now"]);
        for end in WASM.len() + 1..file.len() {
            assert!(end == WASM.len() + 3 || imports(&file[..end], &mut BTreeSet::new()).is_none(), "{end}");
        }
        for i in WASM.len()..file.len() {
            for b in [0, 1, 2, 0x7f, 0x80, 0xff] {
                let mut other = file.clone();
                other[i] = b;
                let _ = imports(&other, &mut BTreeSet::new());
            }
        }
    }

    /// Whatever is in a file, reading it ends with an answer.
    #[test]
    fn broken_files_are_refused() {
        let mut file = vec![0u8; 256];
        file[..6].copy_from_slice(b"\x7fELF\x02\x01");
        (file[0x28], file[0x3a], file[0x3c]) = (64, 64, 2);
        file[64 + 4] = 2;
        for i in 6..file.len() {
            for b in [0, 1, 2, 64, 0x7f, 0xff] {
                let mut other = file.clone();
                other[i] = b;
                let _ = symbols(&other, &mut BTreeSet::new());
            }
        }
        assert!(members(b"!<arch>\nshort").unwrap().is_empty());
        let header = |size: &str| [b"!<arch>\n".as_slice(), &[b' '; 48], format!("{size:<10}`\n").as_bytes()].concat();
        assert!(members(&header("99")).is_none() && members(&header("x")).is_none());
    }
}
