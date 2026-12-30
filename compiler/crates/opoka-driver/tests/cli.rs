//! The commands of `opc`, run as a user runs them.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Runs `opc` in a new directory with one file, and returns the exit code, what it printed and what
/// the file holds afterwards.
fn opc(args: &[&str], text: &str, input: &str) -> (i32, String, String) {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir: PathBuf = std::env::temp_dir().join(format!("opc-test-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("m.op"), text).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_opc")).env("OPC_CACHE", "off")
        .args(args)
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let after = std::fs::read_to_string(dir.join("m.op")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let printed = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.code().unwrap(), printed, after)
}

const GOOD: &str = "fn f(a: u32) -> u32 {\n    return a;\n}\n";
const BAD: &str = "fn f(a: u32) -> u32 {\n    let mut b: u32 = a;\n    b\n}\n";

#[test]
fn check_reports_and_says_what_it_checked() {
    let (code, out, _) = opc(&["check", "m.op"], GOOD, "");
    assert_eq!(code, 0);
    assert!(out.contains("0 problems") && out.contains("ownership, constants)"), "{out}");
    let (code, out, _) = opc(&["check", "m.op"], BAD, "");
    assert_eq!(code, 1);
    assert!(out.contains("error[SYN-16]") && out.contains("m.op:2:9") && out.contains("2 problems"), "{out}");
    let (_, out, _) = opc(&["check", "--json", "m.op"], BAD, "");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["errors"], 2);
}

#[test]
fn fix_fmt_and_edit_change_files() {
    let (code, out, after) = opc(&["fix", "m.op"], BAD, "");
    assert_eq!((code, after.as_str()), (0, "fn f(a: u32) -> u32 {\n    var b: u32 = a;\n    return b;\n}\n"), "{out}");
    let (code, _, after) = opc(&["fix", "--dry-run", "m.op"], BAD, "");
    assert_eq!((code, after.as_str()), (0, BAD));
    let (code, _, after) = opc(&["fmt", "--write", "m.op"], "fn f( ){ }", "");
    assert_eq!((code, after.as_str()), (0, "fn f() {\n}\n"));
    assert_eq!(opc(&["fmt", "--check", "m.op"], "fn f( ){ }", "").0, 1);
    let edit = "@@ replace-node m.f body/stmts[0]/value\na + 1\n@@ end\n";
    let (code, out, after) = opc(&["edit", "m.op"], GOOD, edit);
    assert!(code == 0 && after.contains("return a + 1;"), "{out}");
    let (code, out, after) = opc(&["edit", "m.op"], GOOD, "@@ delete-decl m.g\n");
    assert!(code == 1 && after == GOOD && out.contains("m.g"), "{out}");
}

#[test]
fn questions_are_answered() {
    let (code, out, _) = opc(&["explain", "SYN-16"], "", "");
    assert!(code == 0 && out.contains("**SYN-16.**") && out.contains("03-syntax.md"), "{out}");
    let (code, out, _) = opc(&["next", "m.op"], "fn f(", "");
    assert!(code == 0 && out.contains("may continue with") && out.contains("'self'"), "{out}");
    let (code, out, _) = opc(&["call", "outline", "{\"module\":\"m\"}", "m.op"], GOOD, "");
    assert!(code == 0 && out.contains("\"m.f\""), "{out}");
    let (code, out, _) = opc(&["serve"], "", "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"holes\"}\n");
    assert!(code == 0 && out.trim() == r#"{"jsonrpc":"2.0","id":1,"result":{"holes":[]}}"#, "{out}");
    assert_eq!(opc(&["nothing"], "", "").0, 2);
    assert_eq!(opc(&["check", "missing.op"], "", "").0, 2);
}

#[test]
fn a_directory_is_a_package() {
    let dir: PathBuf = std::env::temp_dir().join(format!("opc-test-{}-packages", std::process::id()));
    let file = |name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let check = |what: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_opc")).env("OPC_CACHE", "off").arg("check").arg("--text").args(what).current_dir(&dir).output().unwrap();
        String::from_utf8(out.stdout).unwrap() + &String::from_utf8(out.stderr).unwrap()
    };
    file("web/src/net/tcp.op", "pub struct Socket {\n}\n\ninternal struct Raw {\n}\n\nstruct Own {\n}\n");
    file("web/src/lib.op", "pub use web.net.tcp.Socket;\ninternal use web.net.tcp.Raw;\n\nfn f(a: &Socket, b: &Raw) {\n}\n");
    file("app/src/main.op", "use web.Socket;\n\nfn main() {\n    let _ = 1;\n}\n\nfn f(a: &Socket) {\n}\n");
    let out = check(&["web", "app"]);
    assert!(out.starts_with("0 problems in 3 modules"), "{out}");
    // A re-export shows no more than the item does, and only to those that it is for (MOD-14, MOD-11).
    file("web/src/more.op", "pub use web.net.tcp.Raw;\npub use web.net.tcp.Own;\n");
    file("app/src/other.op", "use web.Raw;\n\nfn f(a: &Raw) {\n}\n");
    let out = check(&["web", "app"]);
    for expected in ["more.op:1:1: error MOD-14", "more.op:2:1: error MOD-11", "other.op:1:1: error MOD-11", "in: web.more.use.Raw"] {
        assert!(out.contains(expected), "{expected} is missing:\n{out}");
    }
    file("bad/src/No-Name.op", "");
    assert!(check(&["bad"]).contains("lower_snake_case"), "{}", check(&["bad"]));
    std::fs::create_dir_all(dir.join("empty/src")).unwrap();
    assert!(check(&["empty"]).contains("has no file"));
    std::fs::remove_dir_all(&dir).unwrap();
}
