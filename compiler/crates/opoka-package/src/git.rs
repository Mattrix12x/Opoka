//! Packages in Git repositories. The files are read out of the repository's objects and never checked out, so no hook,
//! filter or setting of the repository runs or changes anything.

use crate::files::{check, Files};
use crate::version::Version;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A directory that is removed at the end.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Scratch, String> {
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let at = std::env::temp_dir().join(format!("opc-git-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&at).map_err(|e| format!("cannot create {}: {e}", at.display()))?;
        Ok(Scratch(at))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Git, without questions to the user and without transports that start other programs.
fn git(at: Option<&Path>) -> Command {
    let mut c = Command::new("git");
    c.env("GIT_TERMINAL_PROMPT", "0").env("GIT_ALLOW_PROTOCOL", "https:ssh:file").env("LC_ALL", "C");
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_EXTERNAL_DIFF"] {
        c.env_remove(name);
    }
    if let Some(at) = at {
        c.arg("--git-dir").arg(at);
    }
    c.args(["-c", "core.hooksPath=/dev/null", "-c", "transfer.fsckObjects=true", "-c", "protocol.ext.allow=never", "-c", "core.fsmonitor=false"]);
    c
}

fn output(mut c: Command, what: &str) -> Result<Vec<u8>, String> {
    let out = c.stdin(Stdio::null()).output().map_err(|e| format!("packages are fetched with `git`, which could not be started: {e}"))?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let why: Vec<&str> = said.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("hint:")).collect();
    Err(format!("{what}: {}", why.join("; ")))
}

/// The versions that a repository has, in order: its tags such as `v1.2.0`.
pub fn versions(url: &str) -> Result<Vec<Version>, String> {
    let mut c = git(None);
    c.args(["ls-remote", "--tags", "--refs", "--", url]);
    let out = output(c, &format!("cannot ask {url} for its versions"))?;
    let mut all: Vec<Version> = String::from_utf8_lossy(&out).lines().filter_map(|l| l.rsplit("refs/tags/v").next()?.parse().ok()).collect();
    all.sort_unstable();
    all.dedup();
    Ok(all)
}

/// The files of one version, and the commit that they are from.
pub fn fetch(url: &str, version: Version) -> Result<(String, Files), String> {
    let scratch = Scratch::new()?;
    let at = scratch.0.join("r");
    let mut c = git(None);
    c.args(["init", "--quiet", "--bare", "--template="]).arg(&at);
    output(c, "cannot make a repository")?;
    let mut c = git(Some(&at));
    c.args(["fetch", "--quiet", "--depth", "1", "--no-tags", "--no-write-fetch-head", "--", url, &format!("+refs/tags/v{version}:refs/heads/x")]);
    output(c, &format!("cannot fetch `v{version}` from {url}"))?;
    let mut c = git(Some(&at));
    c.args(["rev-parse", "--verify", "refs/heads/x^{commit}"]);
    let commit = String::from_utf8_lossy(&output(c, "cannot read the tag")?).trim().to_string();
    let mut c = git(Some(&at));
    c.args(["ls-tree", "-r", "-z", "--full-tree", &commit]);
    let list = output(c, "cannot list the files")?;
    let mut names = Vec::new();
    for entry in list.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        // `100644 blob 1a2b..\tsrc/lib.op`
        let entry = std::str::from_utf8(entry).map_err(|_| format!("{url} has a file whose name is not UTF-8"))?;
        let (head, path) = entry.split_once('\t').ok_or("git has listed something that is no file")?;
        let words: Vec<&str> = head.split(' ').collect();
        match words[..] {
            [mode, "blob", id] if mode.starts_with("100") => names.push((id.to_string(), path.to_string())),
            ["120000", ..] => return Err(format!("`{path}` in {url} is a link, and a package has only plain files")),
            _ => return Err(format!("`{path}` in {url} is a repository of its own, and a package has only plain files")),
        }
    }
    let files = blobs(&at, names)?;
    check(&files).map_err(|e| format!("{url} at `v{version}` is no package that can be used: {e}"))?;
    Ok((commit, files))
}

/// The contents of objects.
fn blobs(at: &Path, names: Vec<(String, String)>) -> Result<Files, String> {
    let mut c = git(Some(at));
    c.args(["cat-file", "--batch"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = c.spawn().map_err(|e| format!("cannot start `git`: {e}"))?;
    let mut input = child.stdin.take().expect("it is piped");
    let asked: String = names.iter().map(|n| format!("{}\n", n.0)).collect();
    // Both ends fill up, so one thread writes and this one reads.
    let writer = std::thread::spawn(move || input.write_all(asked.as_bytes()));
    let mut all = Vec::new();
    child.stdout.take().expect("it is piped").read_to_end(&mut all).map_err(|e| format!("cannot read from `git`: {e}"))?;
    let _ = writer.join();
    let _ = child.wait();
    let mut files = Files::new();
    let mut rest = &all[..];
    for (_, path) in names {
        let broken = || format!("git did not give the content of `{path}`");
        let end = rest.iter().position(|b| *b == b'\n').ok_or_else(broken)?;
        let size: usize = std::str::from_utf8(&rest[..end]).ok().and_then(|l| l.rsplit(' ').next()?.parse().ok()).ok_or_else(broken)?;
        let content = rest.get(end + 1..end + 1 + size).ok_or_else(broken)?;
        files.insert(path, content.to_vec());
        rest = rest.get(end + 2 + size..).ok_or("git stopped in the middle of a file")?;
    }
    Ok(files)
}
