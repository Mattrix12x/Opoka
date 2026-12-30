//! Helpers shared by the integration tests.
#![allow(dead_code)]

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..").canonicalize().unwrap()
}

/// Runs `opspec.py COMMAND --all`, the reference implementation (TD-046), and returns its JSON.
pub fn reference(command: &str) -> serde_json::Value {
    let root = repo_root();
    let out = Command::new("python3")
        .arg(root.join("specification/tools/opspec.py"))
        .args([command, "--all"])
        .current_dir(&root)
        .output()
        .expect("the conformance tests need python3 on the PATH");
    assert!(out.status.success(), "opspec.py {command} failed: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).expect("opspec.py printed invalid JSON")
}

/// Runs `opspec.py COMMAND --stdin` on the given texts and returns its JSON.
pub fn reference_on(command: &str, texts: &[String]) -> serde_json::Value {
    let root = repo_root();
    let mut child = Command::new("python3")
        .arg(root.join("specification/tools/opspec.py"))
        .args([command, "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("the conformance tests need python3 on the PATH");
    child.stdin.take().unwrap().write_all(serde_json::to_string(texts).unwrap().as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "opspec.py {command} --stdin failed");
    serde_json::from_slice(&out.stdout).expect("opspec.py printed invalid JSON")
}

/// A small deterministic generator of pseudo-random numbers (xorshift64*).
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    pub fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

/// Every source in the specification that parses: the example files and the chapters' code
/// blocks, as `(name, text)`.
pub fn parsing_sources() -> Vec<(String, String)> {
    reference("parse-json")
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["next"].is_null() && e["error"].is_null())
        .map(|e| (e["name"].as_str().unwrap().to_string(), e["text"].as_str().unwrap().to_string()))
        .collect()
}
