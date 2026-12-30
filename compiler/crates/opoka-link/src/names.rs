//! What an object file asks others for. The names that it uses and does not have are in its table of symbols, in
//! the format ELF, which is that of every target that this compiler makes code for.

use std::collections::BTreeSet;
use std::path::Path;

/// The names that object files and libraries use and do not define themselves.
pub fn missing(files: &[&Path]) -> Result<BTreeSet<String>, String> {
    let mut out = BTreeSet::new();
    for path in files {
        let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let parts = members(&bytes).ok_or_else(|| format!("{} is no library: its parts do not fit in it", path.display()))?;
        for part in parts {
            symbols(part, &mut out).ok_or_else(|| format!("{} is no object file for 64-bit processors", path.display()))?;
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
        if part.starts_with(b"\x7fELF") {
            out.push(part);
        }
        rest = rest.get(60 + size.next_multiple_of(2)..).unwrap_or_default();
    }
    Some(out)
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
