//! `opoka.lock`: exactly which packages a build uses (MOD-16).

use crate::version::Version;
use std::collections::{BTreeMap, BTreeSet};
use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table};

pub const NAME: &str = "opoka.lock";

/// One package that came from elsewhere.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Entry {
    pub version: Version,
    pub git: String,
    pub commit: String,
    /// Of all its files. This is what counts, whatever the repository says later.
    pub hash: String,
    /// What it promises, so that a new version cannot do more without anybody noticing.
    pub unsafe_code: bool,
    pub effects: Option<BTreeSet<String>>,
}

impl Entry {
    /// What this version may do that the one before could not.
    pub fn gains(&self, before: &Entry) -> Vec<String> {
        let mut out = Vec::new();
        if self.unsafe_code && !before.unsafe_code {
            out.push("unsafe code".to_string());
        }
        match (&self.effects, &before.effects) {
            (None, Some(_)) => out.push("any effect".into()),
            (Some(now), Some(old)) => out.extend(now.difference(old).map(|e| format!("the effect `{e}`"))),
            _ => {}
        }
        out
    }
}

pub type Lock = BTreeMap<String, Entry>;

pub fn read(text: &str) -> Result<Lock, String> {
    let wrong = |why: &str| format!("{NAME} {why}; `opc fetch` writes a new one if you remove it");
    let doc: DocumentMut = text.parse().map_err(|_| wrong("is not TOML"))?;
    if doc.get("format").and_then(Item::as_integer) != Some(1) {
        return Err(wrong("has a format that this compiler does not know"));
    }
    let mut out = Lock::new();
    for t in doc.get("package").and_then(Item::as_array_of_tables).into_iter().flat_map(ArrayOfTables::iter) {
        let text = |key: &str| t.get(key).and_then(Item::as_str).map(str::to_string).ok_or_else(|| wrong(&format!("has a package without `{key}`")));
        let effects = t.get("effects").map(|e| e.as_array().into_iter().flat_map(Array::iter).filter_map(|v| v.as_str().map(str::to_string)).collect());
        let entry = Entry {
            version: text("version")?.parse().map_err(|e: String| wrong(&format!("is damaged: {e}")))?,
            git: text("git")?,
            commit: text("commit")?,
            hash: text("hash")?,
            unsafe_code: t.get("unsafe").and_then(Item::as_bool).unwrap_or(true),
            effects,
        };
        if out.insert(text("name")?, entry).is_some() {
            return Err(wrong("has a package twice"));
        }
    }
    Ok(out)
}

pub fn write(lock: &Lock) -> String {
    let mut doc = DocumentMut::new();
    doc["format"] = toml_edit::value(1);
    let mut all = ArrayOfTables::new();
    for (name, e) in lock {
        let mut t = Table::new();
        let version = e.version.to_string();
        for (key, v) in [("name", name.as_str()), ("version", &version), ("git", &e.git), ("commit", &e.commit), ("hash", &e.hash)] {
            t[key] = toml_edit::value(v);
        }
        t["unsafe"] = toml_edit::value(e.unsafe_code);
        if let Some(effects) = &e.effects {
            t["effects"] = toml_edit::value(effects.iter().map(String::as_str).collect::<Array>());
        }
        all.push(t);
    }
    if !all.is_empty() {
        doc["package"] = Item::ArrayOfTables(all);
    }
    format!("# Written by `opc fetch`. It belongs to the source of the package.\n{doc}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_reads_back() {
        let e = |effects: Option<&[&str]>, unsafe_code| Entry {
            version: "1.2.3".parse().unwrap(),
            git: "https://example.org/a.git".into(),
            commit: "c0".into(),
            hash: "f".repeat(64),
            unsafe_code,
            effects: effects.map(|x| x.iter().map(|s| s.to_string()).collect()),
        };
        let lock = Lock::from([("a".to_string(), e(Some(&["alloc", "trap"]), false)), ("b".to_string(), e(None, true))]);
        assert_eq!(read(&write(&lock)).unwrap(), lock);
        assert_eq!(read(&write(&Lock::new())).unwrap(), Lock::new());
        assert!(read("format = 2").is_err() && read("x").is_err() && read("").is_err());
        assert_eq!(e(Some(&["io", "trap"]), true).gains(&e(Some(&["trap"]), false)), ["unsafe code", "the effect `io`"]);
        assert_eq!(e(None, false).gains(&e(Some(&[]), false)), ["any effect"]);
        assert!(e(Some(&[]), false).gains(&e(None, true)).is_empty());
    }
}
