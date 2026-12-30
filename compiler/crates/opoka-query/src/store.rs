//! Results of earlier runs, kept in files and found by the hash of everything that they depend on
//! (TD-018). An entry that is damaged or missing is made again.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How long an entry stays after its last use.
const KEPT: Duration = Duration::from_secs(30 * 24 * 3600);

/// A directory of results that belong to this build of the compiler.
#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
}

/// The hash of several texts, each with its length, so that no two lists have the same bytes.
pub fn key(parts: &[&[u8]]) -> String {
    let mut h = blake3::Hasher::new();
    for p in parts {
        h.update(&(p.len() as u64).to_le_bytes()).update(p);
    }
    h.finalize().to_hex().to_string()
}

impl Store {
    /// The results in a directory. Another build of the compiler has others, because it may see the
    /// same input differently.
    pub fn open(root: &Path) -> Store {
        let me = std::env::current_exe().ok().and_then(|p| std::fs::metadata(p).ok());
        let age = me.as_ref().and_then(|m| m.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
        let size = me.map_or(0, |m| m.len());
        let build = key(&[env!("CARGO_PKG_VERSION").as_bytes(), &age.to_le_bytes(), &size.to_le_bytes()]);
        Store { dir: root.join(&build[..16]) }
    }

    /// Where a user's results are: in what `OPC_CACHE` names, or with the other caches of the user.
    /// `OPC_CACHE=off` keeps nothing.
    pub fn place() -> Option<PathBuf> {
        let set = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
        match set("OPC_CACHE") {
            Some(v) if v == "off" => None,
            Some(v) => Some(PathBuf::from(v)),
            None => set("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(set("HOME")?).join(".cache"))).map(|p| p.join("opc")),
        }
    }

    fn file(&self, key: &str) -> PathBuf {
        let (a, b) = key.split_at(2);
        self.dir.join(a).join(b)
    }

    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        let path = self.file(key);
        let mut bytes = std::fs::read(&path).ok()?;
        let sum = bytes.get(..32)?.to_vec();
        bytes.drain(..32);
        if *blake3::hash(&bytes).as_bytes() != sum[..] {
            return None;
        }
        // What is used stays. Once a day is often enough to say so.
        let day = Duration::from_secs(24 * 3600);
        let old = std::fs::metadata(&path).and_then(|m| m.modified()).ok()?.elapsed().is_ok_and(|a| a > day);
        if old {
            let _ = std::fs::File::options().write(true).open(&path).and_then(|f| f.set_modified(SystemTime::now()));
        }
        Some(bytes)
    }

    /// Keeps a result. If that fails, it is only made again next time.
    pub fn put(&self, key: &str, value: &[u8]) {
        let path = self.file(key);
        let Some(parent) = path.parent() else { return };
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
        // Other compilers may be reading, so the file appears whole.
        let part = parent.join(format!(".opc-{}-{}", std::process::id(), &key[2..18]));
        let bytes = [blake3::hash(value).as_bytes(), value].concat();
        if std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, &path)).is_err() {
            let _ = std::fs::remove_file(&part);
        }
    }

    /// Removes what has not been used for a month, at most once a day.
    pub fn tidy(root: &Path) {
        let stamp = root.join(STAMP);
        if !root.is_dir() || is_fresh(&stamp, Duration::from_secs(24 * 3600)) {
            return;
        }
        let _ = std::fs::write(&stamp, "");
        remove(root, |p| !is_fresh(p, KEPT));
    }

    /// Removes everything that has been kept, and returns how many results that were. Whatever else
    /// is in the directory stays.
    pub fn clear(root: &Path) -> usize {
        let count = remove(root, |_| true);
        let _ = std::fs::remove_file(root.join(STAMP));
        let _ = std::fs::remove_dir(root);
        count
    }
}

const STAMP: &str = "opc-tidied";

fn is_fresh(p: &Path, age: Duration) -> bool {
    std::fs::metadata(p).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a < age))
}

/// Removes the results that `which` chooses. A result is a file whose name and whose directories'
/// names are those that [`Store::file`] gives, so nothing that belongs to others is touched.
fn remove(root: &Path, which: impl Fn(&Path) -> bool) -> usize {
    let hex = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    let inside = |dir: &Path| -> Vec<(PathBuf, String)> {
        std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| Some((e.path(), e.file_name().into_string().ok()?))).collect()
    };
    let mut count = 0;
    for (build, _) in inside(root).into_iter().filter(|x| hex(&x.1, 16)) {
        for (part, _) in inside(&build).into_iter().filter(|x| hex(&x.1, 2)) {
            for (file, _) in inside(&part).into_iter().filter(|x| hex(&x.1, 62) || x.1.starts_with(".opc-")) {
                if which(&file) && std::fs::remove_file(&file).is_ok() {
                    count += 1;
                }
            }
            // Only an empty directory can be removed like this.
            let _ = std::fs::remove_dir(&part);
        }
        let _ = std::fs::remove_dir(&build);
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_come_back_and_other_files_stay() {
        let root = std::env::temp_dir().join(format!("opc-store-{}", std::process::id()));
        let store = Store::open(&root);
        let (a, b) = (key(&[b"a", b"bc"]), key(&[b"ab", b"c"]));
        assert_ne!(a, b, "the parts of a key are told apart");
        store.put(&a, b"one");
        store.put(&b, b"two");
        assert_eq!((store.get(&a).as_deref(), store.get(&b).as_deref()), (Some(&b"one"[..]), Some(&b"two"[..])));
        assert_eq!(store.get(&key(&[b"c"])), None);
        // A damaged entry is no result.
        std::fs::write(store.file(&b), b"short").unwrap();
        assert_eq!(store.get(&b), None);
        // Files of others, also beside and below the store's own.
        let (mine, near) = (root.join("letter.txt"), store.file(&a).with_file_name("notes.txt"));
        std::fs::write(&mine, "").unwrap();
        std::fs::write(&near, "").unwrap();
        Store::tidy(&root);
        assert!(store.get(&a).is_some(), "it is new, so it stays");
        assert_eq!(Store::clear(&root), 2);
        assert!(store.get(&a).is_none() && mine.exists() && near.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
