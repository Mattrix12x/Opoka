//! The options of `opc` about the optimiser: policies, rules, profiles and backends.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A directory that goes when the test ends.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let at = std::env::temp_dir().join(format!("opc-optimiser-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&at).expect("writable");
        Dir(at)
    }
    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.0.join(name), text).expect("writable");
    }
    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.0.join(name)).expect("it was written")
    }
    /// Runs a program in the directory: its status, standard output and standard error.
    fn run(&self, program: impl AsRef<std::ffi::OsStr>, args: &[&str]) -> (i32, String, String) {
        let done = Command::new(program).args(args).env("OPC_CACHE", "off").current_dir(&self.0).output().expect("it runs");
        let text = |b: Vec<u8>| String::from_utf8(b).expect("UTF-8");
        (done.status.code().unwrap_or(-1), text(done.stdout), text(done.stderr))
    }
    fn opc(&self, args: &[&str]) -> (i32, String, String) {
        self.run(env!("CARGO_BIN_EXE_opc"), args)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const PROGRAM: &str = "use std.io;

fn weigh(x: u32) -> u32 {
    var sum: u32 = 0;
    for i in 0_u32..x % 10 {
        sum += i * x % 7;
        if sum > 1000000 {
            sum = 0;
        }
    }
    return sum;
}

fn main() effects [io, trap] {
    var all: u32 = 0;
    for x in 0_u32..1000 {
        all += weigh(x);
        all += weigh(x + 5);
    }
    io.println(f\"{all}\");
}
";

#[test]
fn a_policy_chooses_and_cannot_break_anything() {
    let d = Dir::new("policy");
    d.write("m.op", PROGRAM);
    let release = ["--release", "--backend", "cranelift"];
    let (status, out, _) = d.opc(&[&["run"], &release[..], &["--decisions", "usual", "m.op"]].concat());
    assert_eq!(status, 0);
    let usual = d.read("usual");
    let line = usual.lines().find(|l| l.starts_with("inline m.weigh into m.main at 17:")).expect("this is decided");
    let (key, answer) = line.split_once(" = ").expect("a decision");
    let other = if answer.starts_with("yes") { "no" } else { "yes" };
    d.write("policy", &format!("// from somewhere\n{key} = {other}\ninline nothing into m.main at 1:1 = yes\n{} = perhaps\n", key.replace("17:", "18:")));
    let (status, now, said) = d.opc(&[&["run"], &release[..], &["--policy", "policy", "--decisions", "log", "m.op"]].concat());
    assert_eq!((status, &now), (0, &out));
    let log = d.read("log");
    assert!(log.contains(&format!("{key} = {other}  // by the policy, usually ")), "{log}");
    assert_eq!(said.lines().count(), 2, "{said}");
    assert!(said.contains("policy, line 4: `perhaps` is no answer for") && said.contains("policy, line 3: nothing asks for `inline nothing into m.main at 1:1`"), "{said}");
    // A log is a policy that changes nothing.
    let (_, _, said) = d.opc(&[&["emit"], &release[..], &["--policy", "log", "--decisions", "again", "m.op"]].concat());
    assert_eq!(said, "");
    let answers = |text: &str| text.lines().map(|l| l.split("  // ").next().expect("a part").to_string()).collect::<Vec<_>>();
    assert_eq!(answers(&d.read("again")), answers(&log));
    let (status, _, said) = d.opc(&["emit", "--release", "--policy", "m.op", "m.op"]);
    assert!(status == 2 && said.contains("m.op, line 1: a decision is written `KEY = ANSWER`"), "{said}");
}

#[test]
fn rules_from_others_need_a_proof() {
    if Command::new("z3").arg("--version").output().is_err() {
        return println!("rules are not tested, because there is no `z3`");
    }
    let d = Dir::new("rules");
    d.write("m.lir", "lir 1\nfn export @f c (v0: i32) -> i32 {\nb0:\n  v1 = int i32 3\n  v2 = and i32 v0, v1\n  v3 = xor i32 v2, v1\n  return v3\n}\n");
    d.write("good", "low: (xor (and x C) C) => (and (not x) C)\n");
    d.write("bad", "// a model was sure\navg: (add (and x y) (lshr (xor x y) 1)) => (lshr (add x y) 1)\n");
    assert_eq!(d.opc(&["rules", "good"]), (0, "low: right for all numbers of 5 combinations of types\n".into(), "".into()));
    let (status, out, _) = d.opc(&["rules", "bad"]);
    assert!(status == 1 && out.starts_with("avg: wrong for i8: v0 = "), "{out}");
    let (_, out, _) = d.opc(&["emit", "--release", "m.lir"]);
    assert!(out.contains("xor i32") && !out.contains("not i32"), "{out}");
    let (status, out, said) = d.opc(&["emit", "--release", "--rules", "good", "m.lir"]);
    assert!(status == 0 && out.contains("not i32 v0") && !out.contains("xor"), "{out}{said}");
    let (status, _, said) = d.opc(&["emit", "--release", "--rules", "bad", "m.lir"]);
    assert!(status == 2 && said.contains("the rule `avg` is not used, because it is wrong for i8"), "{said}");
}

#[test]
fn profiles_are_for_the_program_that_made_them() {
    let d = Dir::new("profile");
    d.write("m.op", PROGRAM);
    assert_eq!(d.opc(&["build", "--profile-to", "counts", "-o", "counting", "m.op"]).0, 0);
    let (status, out, _) = d.run(Path::new("./counting").canonicalize().unwrap_or(d.0.join("counting")), &[]);
    assert_eq!(status, 0);
    let profile = std::fs::read(d.0.join("counts")).expect("the program has written it");
    assert!(profile.starts_with(b"OPPROF1\n") && profile.len().is_multiple_of(8));
    let (_, plain, _) = d.opc(&["emit", "--release", "m.op"]);
    let (status, lir, said) = d.opc(&["emit", "--release", "--profile", "counts", "m.op"]);
    assert_eq!((status, said.as_str()), (0, ""));
    // The reset of the sum never ran.
    assert!(lir != plain && lir.contains(" cold:"), "{lir}");
    let (status, now, _) = d.opc(&["run", "--release", "--profile", "counts", "m.op"]);
    assert_eq!((status, now), (0, out));
    d.write("other.op", "fn main() {\n}\n");
    let (status, _, said) = d.opc(&["build", "--release", "--profile", "counts", "other.op"]);
    assert!(status == 2 && said.contains("this is the profile of another program"), "{said}");
}

#[test]
fn options_that_make_no_sense_are_refused() {
    let d = Dir::new("options");
    d.write("m.op", PROGRAM);
    for (args, what) in [
        (&["build", "--without", "magic", "--release", "m.op"][..], "the optimiser has no pass `magic`; it has inline, "),
        (&["build", "--policy", "x", "m.op"], "options of the optimiser need `--release`"),
        (&["build", "--backend", "gcc", "m.op"], "there is no backend `gcc`; there are `llvm` and `cranelift`"),
        (&["build", "--release", "--cpu", "i8080", "m.op"], "knows no processor `i8080` for "),
        (&["build", "--release", "--policy"], "`--policy` needs a value"),
        (&["emit", "--release", "--profile", "m.op", "m.op"], "m.op: this is no profile"),
    ] {
        let (status, _, said) = d.opc(args);
        assert!(status == 2 && said.contains(what), "{args:?}: {said}");
    }
    // Every pass can be left out, and the program does the same.
    let (_, expected, _) = d.opc(&["run", "m.op"]);
    for pass in ["inline", "simplify", "flow", "thread", "hoist", "memory", "ranges", "dead", "repeat", "inline,simplify,flow,thread,hoist,memory,ranges,dead,repeat"] {
        assert_eq!(d.opc(&["run", "--release", "--backend", "cranelift", "--without", pass, "m.op"]), (0, expected.clone(), "".into()), "{pass}");
    }
}

/// Without a Clang, `--release` still works and says who makes the code.
#[test]
fn llvm_is_not_needed() {
    let d = Dir::new("llvm");
    d.write("m.op", PROGRAM);
    let done = Command::new(env!("CARGO_BIN_EXE_opc")).args(["run", "--release", "m.op"]).env("OPC_CACHE", "off").env("OPC_CLANG", "no-such-clang").current_dir(&d.0).output().expect("it runs");
    let said = String::from_utf8_lossy(&done.stderr);
    assert!(done.status.success() && said.starts_with("opc: Cranelift makes the machine code, because `no-such-clang` cannot be run"), "{said}");
}
