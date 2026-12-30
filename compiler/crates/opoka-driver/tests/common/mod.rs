//! What tests of `opc` from the outside need.
#![allow(dead_code)]

use std::path::PathBuf;
use std::process::Command;

/// A directory with packages, a shelf and a cache of its own.
pub struct Place(pub PathBuf);

impl Place {
    pub fn new(name: &str) -> Place {
        let at = std::env::temp_dir().join(format!("opc-packages-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(&at).unwrap();
        Place(at)
    }
    pub fn write(&self, path: &str, text: &str) {
        let file = self.0.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    /// Runs `opc` in a package. Returns whether it was content, and all that it said.
    pub fn opc(&self, dir: &str, args: &[&str]) -> (bool, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_opc"))
            .args(args)
            .current_dir(self.0.join(dir))
            .env("OPC_PACKAGES", self.0.join("shelf"))
            .env("OPC_CACHE", self.0.join("cache"))
            .output()
            .unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr))
    }
    pub fn good(&self, dir: &str, args: &[&str]) -> String {
        let (ok, said) = self.opc(dir, args);
        assert!(ok, "opc {}: {said}", args.join(" "));
        said
    }
    pub fn bad(&self, dir: &str, args: &[&str], why: &[&str]) {
        let (ok, said) = self.opc(dir, args);
        assert!(!ok && why.iter().all(|w| said.contains(w)), "opc {}: {said}", args.join(" "));
    }
    pub fn git(&self, dir: &str, args: &[&str]) {
        let c = Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.org", "-c", "init.defaultBranch=main"]).args(args).current_dir(self.0.join(dir)).output().unwrap();
        assert!(c.status.success(), "git {}: {}", args.join(" "), String::from_utf8_lossy(&c.stderr));
    }
    /// Commits what a package is now as a version.
    pub fn release(&self, dir: &str, version: &str) {
        if !self.0.join(dir).join(".git").exists() {
            self.git(dir, &["init", "-q"]);
        }
        self.git(dir, &["add", "-A"]);
        self.git(dir, &["commit", "-qm", version, "--allow-empty"]);
        self.git(dir, &["tag", "-f", &format!("v{version}")]);
    }
    pub fn url(&self, dir: &str) -> String {
        format!("file://{}", self.0.join(dir).display())
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
