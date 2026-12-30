//! The files of a package, their hash, and the place where fetched packages are kept (MOD-16).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Files by their paths in the package, with `/` between the parts.
pub type Files = BTreeMap<String, Vec<u8>>;

/// More than this is no package of source code.
const MOST_BYTES: usize = 256 << 20;
const MOST_FILES: usize = 20_000;

/// The hash of a package: of the paths and contents of all of its files, each with its length.
pub fn hash(files: &Files) -> String {
    let mut h = blake3::Hasher::new();
    h.update(b"opoka package 1\n");
    for (path, bytes) in files {
        for part in [path.as_bytes(), bytes] {
            h.update(&(part.len() as u64).to_le_bytes()).update(part);
        }
    }
    h.finalize().to_hex().to_string()
}

/// Checks that files can be written below a directory on every system, and nowhere else.
pub fn check(files: &Files) -> Result<(), String> {
    if files.len() > MOST_FILES || files.values().map(Vec::len).sum::<usize>() > MOST_BYTES {
        return Err(format!("it has {} files, and a package has at most {MOST_FILES}, with {} MiB in all", files.len(), MOST_BYTES >> 20));
    }
    let mut seen = BTreeSet::new();
    for path in files.keys() {
        let reserved = |p: &str| {
            let stem = p.split('.').next().unwrap_or(p).to_ascii_lowercase();
            matches!(stem.as_str(), "con" | "prn" | "aux" | "nul") || stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.ends_with(|c: char| c.is_ascii_digit())
        };
        let bad = |p: &str| p.is_empty() || p == "." || p == ".." || p.eq_ignore_ascii_case(".git") || p.ends_with(['.', ' ']) || p.contains(['\\', ':', '*', '?', '"', '<', '>', '|']) || p.chars().any(char::is_control) || reserved(p);
        if path.split('/').any(bad) {
            return Err(format!("it has a file `{}`, whose name some systems cannot have", path.escape_debug()));
        }
        // Some systems do not tell large letters from small ones.
        if !seen.insert(path.to_lowercase()) {
            return Err(format!("it has two files whose names differ only in large and small letters: `{path}`"));
        }
    }
    let mut last = "";
    for path in seen.iter() {
        if !last.is_empty() && path.starts_with(&format!("{last}/")) {
            return Err(format!("it has a file and a directory with the name `{last}`"));
        }
        last = path;
    }
    Ok(())
}

/// Every file below a directory. Links are refused, because they can lead anywhere.
pub fn below(root: &Path) -> Result<Files, String> {
    let mut out = Files::new();
    let mut open = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = open.pop() {
        let wrong = |e: std::io::Error| format!("cannot read {}: {e}", dir.display());
        for entry in std::fs::read_dir(&dir).map_err(wrong)? {
            let entry = entry.map_err(wrong)?;
            let name = entry.file_name().into_string().map_err(|n| format!("{} has a file whose name is not UTF-8: {n:?}", dir.display()))?;
            let (path, kind) = (format!("{prefix}{name}"), entry.file_type().map_err(wrong)?);
            if kind.is_dir() {
                open.push((entry.path(), path + "/"));
            } else if kind.is_file() {
                out.insert(path, std::fs::read(entry.path()).map_err(|e| format!("cannot read {}: {e}", entry.path().display()))?);
            } else {
                return Err(format!("{} is no plain file", entry.path().display()));
            }
        }
    }
    Ok(out)
}

/// Whether a path fits a pattern, whose `*` stands for any part of one name.
pub fn fits(pattern: &str, path: &str) -> bool {
    fn part(p: &[u8], s: &[u8]) -> bool {
        match p.split_first() {
            None => s.is_empty(),
            Some((b'*', rest)) => (0..=s.len()).any(|i| part(rest, &s[i..])),
            Some((c, rest)) => s.first() == Some(c) && part(rest, &s[1..]),
        }
    }
    let (a, b): (Vec<&str>, Vec<&str>) = (pattern.split('/').collect(), path.split('/').collect());
    a.len() == b.len() && a.iter().zip(&b).all(|(p, s)| part(p.as_bytes(), s.as_bytes()))
}

/// Where packages from elsewhere are kept, each in a directory that has its hash as the name. What is there never
/// changes, and is checked whenever it is used.
#[derive(Clone, Debug)]
pub struct Shelf(pub PathBuf);

impl Shelf {
    /// In what `OPC_PACKAGES` names, or with the other data of the user.
    pub fn place() -> Result<Shelf, String> {
        let set = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        let at = set("OPC_PACKAGES")
            .or_else(|| Some(set("XDG_DATA_HOME").or_else(|| Some(set("HOME")?.join(".local").join("share"))).or_else(|| set("LOCALAPPDATA"))?.join("opc").join("packages")));
        at.map(Shelf).ok_or_else(|| "there is no place for packages; name a directory with OPC_PACKAGES".to_string())
    }

    fn dir(&self, hash: &str) -> Option<PathBuf> {
        let plain = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        plain.then(|| self.0.join(hash))
    }

    /// The files with a hash, if they are here. If they have changed, that is an error and no other package.
    pub fn get(&self, hash_: &str) -> Result<Option<(PathBuf, Files)>, String> {
        let dir = self.dir(hash_).ok_or_else(|| format!("`{hash_}` is no hash of a package"))?;
        if !dir.is_dir() {
            return Ok(None);
        }
        let files = below(&dir)?;
        let now = hash(&files);
        if now != hash_ {
            return Err(format!("the files in {} have been changed: their hash is {now}. Remove the directory, and `opc fetch` gets the package again", dir.display()));
        }
        Ok(Some((dir, files)))
    }

    /// Where a version was from when it was last fetched: its commit and its hash. This only saves asking again.
    pub fn known(&self, url: &str, version: &str) -> Option<(String, String)> {
        let text = std::fs::read_to_string(self.note(url, version)).ok()?;
        let (commit, hash) = text.trim_end().split_once(' ')?;
        Some((commit.to_string(), hash.to_string()))
    }
    pub fn remember(&self, url: &str, version: &str, commit: &str, hash: &str) {
        let at = self.note(url, version);
        let _ = at.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(at, format!("{commit} {hash}\n"));
    }
    fn note(&self, url: &str, version: &str) -> PathBuf {
        self.0.join("versions").join(blake3::hash(format!("{url}\n{version}").as_bytes()).to_hex().as_str())
    }

    /// Keeps files, and returns their hash.
    pub fn put(&self, files: &Files) -> Result<String, String> {
        check(files)?;
        let name = hash(files);
        let dir = self.dir(&name).expect("this is a hash");
        if self.get(&name)?.is_some() {
            return Ok(name);
        }
        // Others may look for it at the same time, so it appears whole.
        let part = self.0.join(format!(".new-{}-{}", std::process::id(), &name[..16]));
        let wrong = |e: std::io::Error| format!("cannot write to {}: {e}", self.0.display());
        let _ = std::fs::remove_dir_all(&part);
        for (path, bytes) in files {
            let file = part.join(path);
            std::fs::create_dir_all(file.parent().expect("it is below a directory")).map_err(wrong)?;
            std::fs::write(&file, bytes).map_err(wrong)?;
        }
        if let Err(e) = std::fs::rename(&part, &dir) {
            let _ = std::fs::remove_dir_all(&part);
            if self.get(&name)?.is_none() {
                return Err(wrong(e));
            }
        }
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_stay_in_their_directory() {
        for (pattern, path, yes) in [
            ("a/b.txt", "a/b.txt", true), ("a/*.txt", "a/b.txt", true), ("a/*.txt", "a/b/c.txt", false), ("*", "x", true), ("*", "x/y", false),
            ("a*b*c", "aXbYc", true), ("a*b*c", "acb", false), ("*.bin", ".bin", true),
        ] {
            assert_eq!(fits(pattern, path), yes, "{pattern} {path}");
        }
    }

    #[test]
    fn names_that_lead_elsewhere_are_refused() {
        let one = |p: &str| Files::from([(p.to_string(), Vec::new())]);
        for bad in ["../x", "a/../../x", "/etc/x", "a//b", ".git/hooks/x", "a/.GIT/config", "C:x", "a\\b", "nul", "a/COM1.txt", "a/b ", "a\n", "x."] {
            assert!(check(&one(bad)).is_err(), "{bad}");
        }
        for good in ["opoka.toml", "src/a/b.op", "docs/com.md", ".gitignore", "a b.txt"] {
            assert!(check(&one(good)).is_ok(), "{good}");
        }
        let two = |a: &str, b: &str| Files::from([(a.to_string(), Vec::new()), (b.to_string(), Vec::new())]);
        assert!(check(&two("a/X", "a/x")).is_err() && check(&two("a", "a/x")).is_err() && check(&two("a", "ab/x")).is_ok());
    }

    #[test]
    fn a_shelf_gives_back_what_was_put_there_and_nothing_else() {
        let root = std::env::temp_dir().join(format!("opc-shelf-{}", std::process::id()));
        let shelf = Shelf(root.clone());
        let files = Files::from([("opoka.toml".to_string(), b"x".to_vec()), ("src/lib.op".to_string(), b"fn f() {\n}\n".to_vec())]);
        let name = shelf.put(&files).unwrap();
        assert_eq!(shelf.put(&files).unwrap(), name);
        assert_eq!(shelf.get(&name).unwrap().unwrap().1, files);
        // The same bytes in other files are another package.
        let other = Files::from([("opoka.tomlx".to_string(), Vec::new()), ("src/lib.op".to_string(), b"fn f() {\n}\n".to_vec())]);
        assert_ne!(hash(&other), name);
        assert!(shelf.get(&"0".repeat(64)).unwrap().is_none());
        assert!(shelf.get("../..").is_err());
        std::fs::write(root.join(&name).join("src/lib.op"), "fn g() {\n}\n").unwrap();
        assert!(shelf.get(&name).unwrap_err().contains("have been changed"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
