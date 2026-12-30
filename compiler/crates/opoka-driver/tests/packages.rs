//! Packages from the outside: `opc` in directories with manifests, and repositories that it fetches from.

mod common;

use common::Place;
use std::path::Path;
use std::process::Command;


fn manifest(name: &str, version: &str, kind: &str, more: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"{version}\"\nlanguage = \"0.1\"\nkind = \"{kind}\"\n{more}")
}

const SAFE: &str = "unsafe = false\n";

#[test]
fn a_new_package_works_at_once() {
    let p = Place::new("new");
    p.good(".", &["new", "app"]);
    p.good(".", &["new", "--library", "my-tools"]);
    p.bad(".", &["new", "app"], &["already"]);
    p.bad(".", &["new", "Shapes"], &["lower_snake_case"]);
    p.bad(".", &["new", "json"], &["comes with the compiler"]);
    assert_eq!(p.good("app", &["run"]), "Hello, world!\n");
    assert!(p.good("app/src", &["test"]).contains("1 passed, 0 failed"), "from a directory inside");
    assert!(p.good("my-tools", &["test"]).contains("test my_tools.finds_the_larger ... ok"));
    assert_eq!(p.good("app", &["fmt", "--check"]) + &p.good("my-tools", &["fmt", "--check"]), "");
    p.bad("my-tools", &["build"], &["is a library"]);
    p.bad(".", &["check"], &["needs files, or a package"]);
    if cfg!(target_os = "linux") {
        p.good("app", &["build"]);
        let out = Command::new(p.0.join("app/build/debug/app")).output().unwrap();
        assert_eq!(out.stdout, b"Hello, world!\n");
    }
}

#[test]
fn mistakes_in_manifests_have_places() {
    let p = Place::new("manifests");
    p.write("a/src/lib.op", "fn f() {\n}\n");
    let cases: &[(&str, &[&str])] = &[
        ("", &["the manifest has no `[package]`"]),
        ("[package", &["MOD-1", "not TOML"]),
        ("[package]\nname = \"a\"\nversio = \"0.1.0\"\nlanguage = \"0.1\"\nkind = \"library\"\nunsafe = false\n", &["`[package]` has no `versio`", "write `version`", "does not say its `version`", "opoka.toml:3:1"]),
        (&manifest("A", "0.1.0", "library", SAFE), &["MOD-2", "lower_snake_case"]),
        (&manifest("a", "0.1", "library", SAFE), &["MOD-19", "three numbers"]),
        (&manifest("a", "0.1.0", "program", SAFE), &["`library` or an `executable`"]),
        (&manifest("a", "0.1.0", "library", "unsafe = \"no\"\n"), &["`true` or `false`"]),
        (&manifest("a", "0.1.0", "library", "unsafe = false\neffects = [\"net\"]\n"), &["MOD-20", "no effect `net`"]),
        (&manifest("a", "0.1.0", "library", "unsafe = false\n[dependencies]\nb = \"1.0.0\"\n"), &["MOD-21", "says where it comes from"]),
        (&manifest("a", "0.1.0", "library", "unsafe = false\n[dependencies]\nb = { git = \"ext::sh -c id\", version = \"1.0.0\" }\n"), &["MOD-21", "not an address"]),
        (&manifest("a", "0.1.0", "library", "unsafe = false\n[dependencies]\nb = { git = \"--upload-pack=x\", version = \"1.0.0\" }\n"), &["not an address"]),
        (&manifest("a", "0.1.0", "library", "unsafe = false\n[dependencies]\nb = { git = \"https://example.org/b\" }\n"), &["does not say its version"]),
        (&manifest("a", "0.1.0", "library", "unsafe = false\n[dependencies]\nb = { path = \"../b\" }\n"), &["there is no package in"]),
        (&manifest("a", "0.1.0", "library", "unsafe = false\n[dependencies]\na = { path = \".\" }\n"), &["cannot depend on itself"]),
        (&manifest("a", "0.1.0", "library", "unsafe = false\n[features]\nx = [\"y\"]\n"), &["MOD-22", "no feature of this package"]),
        (&manifest("a", "0.1.0", "library", "unsafe = false\n[build]\ninputs = [\"../secret\"]\n"), &["CMP-5", "not a path inside"]),
        (&manifest("a", "0.1.0", "library", "unsafe = false\n[build]\nlink = [\"-Wl,-rpath\"]\n"), &["FFI-6"]),
        (&manifest("a", "0.1.0", "library", "unsafe = false\n[build]\ntargets = [\"vax\"]\n"), &["there is no target `vax`"]),
        (&manifest("a", "0.1.0", "executable", SAFE), &["main.op", "is not there"]),
        (&manifest("a", "0.1.0", "library", SAFE).replace("0.1\"\nkind", "9.9\"\nkind"), &["version `9.9` of the language"]),
    ];
    for (text, why) in cases {
        p.write("a/opoka.toml", text);
        p.bad("a", &["check"], why);
    }
}

#[test]
fn packages_keep_their_promises() {
    let p = Place::new("promises");
    let lib = |more: &str, code: &str| {
        p.write("a/opoka.toml", &manifest("a", "0.1.0", "library", more));
        p.write("a/src/lib.op", code);
    };
    let danger = "fn f(x: &u32) -> u32 {\n    unsafe(\"it is a borrow\") {\n        return Ptr.from(x).read();\n    }\n}\n";
    let danger = format!("use core.ptr.Ptr;\n\n{danger}");
    lib("unsafe = true\n", &danger);
    p.good("a", &["check"]);
    lib(SAFE, &danger);
    p.bad("a", &["check"], &["MOD-3", "`unsafe = false`"]);
    let talks = "use std.io;\n\nfn f() effects [io] {\n    io.println(\"x\");\n}\n";
    lib("unsafe = false\neffects = [\"io\"]\n", talks);
    p.good("a", &["check"]);
    lib("unsafe = false\neffects = [\"alloc\", \"trap\"]\n", talks);
    p.bad("a", &["check"], &["MOD-20", "has the effect `io`", "[alloc, trap]"]);
    lib("unsafe = false\neffects = []\n", "fn f() {\n}\n");
    p.bad("a", &["check"], &["MOD-20", "`trap`", "effects []"]);
    // A callback says what it does, and a module can be anywhere.
    lib("unsafe = false\neffects = [\"trap\"]\n", "fn f(g: &fn() effects [io]) {\n}\n");
    p.bad("a", &["check"], &["MOD-20"]);
    lib("unsafe = false\neffects = [\"trap\"]\n", "fn f() {\n}\n");
    p.write("a/src/deep/er.op", talks);
    p.bad("a", &["check"], &["MOD-20", "src/deep/er.op"]);
}

#[test]
fn only_dependencies_can_be_used() {
    let p = Place::new("uses");
    p.write("c/opoka.toml", &manifest("c", "0.1.0", "library", SAFE));
    p.write("c/src/lib.op", "pub fn deep() effects [] -> u32 {\n    return 7;\n}\n");
    p.write("b/opoka.toml", &manifest("b", "0.1.0", "library", "unsafe = false\n[dependencies]\nc = { path = \"../c\" }\n"));
    p.write("b/src/lib.op", "pub use c.deep;\n\npub fn near() effects [] -> u32 {\n    return deep() + 0;\n}\n\n@test\nfn wrong() {\n    trap(\"tests of others do not run\");\n}\n\n@cfg(test)\npub fn only_in_tests() {\n}\n".replace("deep() + 0", "deep()").as_str());
    p.write("a/opoka.toml", &manifest("a", "0.1.0", "executable", "unsafe = false\n[dependencies]\nb = { path = \"../b\" }\n"));
    let main = |uses: &str, value: &str| p.write("a/src/main.op", &format!("{uses}use std.io;\n\nfn main() effects [alloc, io, trap] {{\n    io.println({value});\n}}\n"));
    // What `b` hands on is `b`'s.
    main("use b.deep;\nuse b.near;\n", "deep() * near()");
    assert_eq!(p.good("a", &["run"]), "49\n");
    assert!(p.good("a", &["test"]).contains("0 passed, 0 failed"));
    main("use c.deep;\n", "deep()");
    p.bad("a", &["check"], &["MOD-5", "the manifest of `a` does not list it as a dependency", "opc add c"]);
    main("", "c.deep()");
    p.bad("a", &["check"], &["error"]);
    main("use b.only_in_tests;\n", "1");
    p.bad("a", &["check"], &["only_in_tests"]);
    assert!(p.good("a", &["tree"]).contains("    `-- c 0.1.0"));
    // Nor in a circle.
    p.write("c/opoka.toml", &manifest("c", "0.1.0", "library", "unsafe = false\n[dependencies]\nb = { path = \"../b\" }\n"));
    p.bad("a", &["check"], &["MOD-2", "in a circle"]);
}

#[test]
fn features_and_files_are_chosen_by_the_manifest() {
    let p = Place::new("features");
    p.write("b/opoka.toml", &manifest("b", "0.1.0", "library", "unsafe = false\n[features]\ndefault = [\"small\"]\nsmall = []\nlarge = [\"huge\"]\nhuge = []\n[build]\ninputs = [\"data/*.txt\"]\n"));
    p.write("b/data/one.txt", "eins");
    p.write("b/data/two.txt", "zwei!");
    p.write("b/data/other.bin", "no");
    let on = |f: &str| format!("@cfg(feature(\"{f}\"))\npub fn {f}() effects [] -> u32 {{\n    return 1;\n}}\n\n@cfg(none(feature(\"{f}\")))\npub fn {f}() effects [] -> u32 {{\n    return 0;\n}}\n\n");
    p.write("b/src/lib.op", &format!("use core.build;\n\npub const ONE: static Span[u8] = build.embed(\"data/one.txt\");\n\npub fn two() effects [] -> usize {{\n    return build.embed(\"data/two.txt\").len();\n}}\n\n{}{}{}", on("small"), on("large"), on("huge")));
    let app = |how: &str| {
        p.write("a/opoka.toml", &manifest("a", "0.1.0", "executable", &format!("unsafe = false\n[dependencies]\nb = {{ path = \"../b\"{how} }}\n")));
        p.write("a/src/main.op", "use std.io;\n\nfn main() effects [alloc, io, trap] {\n    io.println(f\"{b.small()}{b.large()}{b.huge()} {b.ONE.len()} {b.two()}\");\n}\n");
    };
    app("");
    assert_eq!(p.good("a", &["run"]), "100 4 5\n");
    app(", features = [\"large\"]");
    assert_eq!(p.good("a", &["run"]), "111 4 5\n");
    app(", features = [\"large\"], default = false");
    assert_eq!(p.good("a", &["run"]), "011 4 5\n");
    app(", features = [\"none\"]");
    p.bad("a", &["check"], &["MOD-22", "it has default, huge, large, small"]);
    // The content is part of what results depend on.
    app("");
    p.write("b/data/two.txt", "zwei!!");
    assert_eq!(p.good("a", &["run"]), "100 4 6\n");
    p.write("b/data/two.txt", "");
    std::fs::remove_file(p.0.join("b/data/two.txt")).unwrap();
    p.bad("a", &["check"], &["CMP-5", "does not list `data/two.txt`"]);
    p.write("b/src/lib.op", "@cfg(feature(\"smal\"))\nfn f() {\n}\n");
    p.bad("b", &["check"], &["CMP-7", "does not declare the feature `smal`"]);
}

#[test]
fn versions_are_the_oldest_that_fit_and_stay() {
    let p = Place::new("versions");
    let lib = |name: &str, version: &str, more: &str, value: u32| {
        p.write(&format!("{name}/opoka.toml"), &manifest(name, version, "library", more));
        p.write(&format!("{name}/src/lib.op"), &format!("pub fn value() effects [] -> u32 {{\n    return {value};\n}}\n"));
        p.release(name, version);
    };
    for (v, n) in [("1.0.0", 100), ("1.1.0", 110), ("1.2.0", 120), ("2.0.0", 200)] {
        lib("base", v, "unsafe = false\neffects = []\n", n);
    }
    let base = p.url("base");
    lib("tool", "0.1.0", &format!("unsafe = false\n[dependencies]\nbase = {{ git = \"{base}\", version = \"1.1.0\" }}\n"), 1);
    p.write("tool/src/lib.op", "pub fn value() effects [] -> u32 {\n    return base.value();\n}\n");
    p.release("tool", "0.1.0");
    let app = |version: &str| {
        p.write("a/opoka.toml", &manifest("a", "0.1.0", "executable", &format!("unsafe = false\n\n# These two:\n[dependencies]\nbase = {{ git = \"{base}\", version = \"{version}\" }}\ntool = {{ git = \"{}\", version = \"0.1.0\" }}\n", p.url("tool"))));
        p.write("a/src/main.op", "use std.io;\n\nfn main() effects [alloc, io, trap] {\n    io.println(base.value() + tool.value());\n}\n");
    };
    app("1.0.0");
    p.bad("a", &["check"], &["opc fetch"]);
    p.good("a", &["fetch"]);
    assert_eq!(p.good("a", &["run"]), "220\n", "both use 1.1.0, although 1.2.0 is there");
    assert_eq!(p.good("a", &["fetch"]), "nothing has changed\n");
    let lock = std::fs::read_to_string(p.0.join("a/opoka.lock")).unwrap();
    // Without the shelf, the lock file still says what has to come.
    std::fs::remove_dir_all(p.0.join("shelf")).unwrap();
    p.bad("a", &["run"], &["is not on this machine yet", "MOD-16"]);
    assert_eq!(p.good("a", &["fetch"]), "nothing has changed; got 3 packages\n");
    assert_eq!(std::fs::read_to_string(p.0.join("a/opoka.lock")).unwrap(), lock);
    assert_eq!(p.good("a", &["update", "base"]).lines().next(), Some("base also has 2.0.0, which may not work with code for 1.0.0; `opc add base --git URL --version 2.0.0` tries it".replace("URL", &base).as_str()));
    assert_eq!(p.good("a", &["run"]), "240\n");
    assert!(std::fs::read_to_string(p.0.join("a/opoka.toml")).unwrap().contains("# These two:"));
    // No version of `base` fits both. The manifest is what it was before.
    let before = std::fs::read_to_string(p.0.join("a/opoka.toml")).unwrap();
    p.bad("a", &["add", "base", "--git", &base, "--version", "2.0.0"], &["MOD-19", "`tool` needs 1.1.0", "`a` needs 2.0.0"]);
    p.bad("a", &["add", "base", "--git", &base, "--version", "1.9.0"], &["cannot fetch `v1.9.0`"]);
    assert_eq!(std::fs::read_to_string(p.0.join("a/opoka.toml")).unwrap(), before);
    // A directory that the root names is used by all.
    p.write("mine/opoka.toml", &manifest("base", "1.5.0", "library", SAFE));
    p.write("mine/src/lib.op", "pub fn value() effects [] -> u32 {\n    return 5;\n}\n");
    p.good("a", &["add", "base", "--path", "../mine"]);
    assert_eq!(p.good("a", &["run"]), "10\n");
    p.good("a", &["remove", "tool"]);
    p.bad("a", &["remove", "tool"], &["no dependency `tool`"]);
}

#[test]
fn nobody_changes_a_package_in_secret() {
    let p = Place::new("trust");
    let lib = |version: &str, more: &str, code: &str| {
        p.write("base/opoka.toml", &manifest("base", version, "library", more));
        p.write("base/src/lib.op", code);
        p.release("base", version);
    };
    let quiet = "pub fn value() effects [] -> u32 {\n    return 1;\n}\n";
    lib("1.0.0", "unsafe = false\neffects = []\n", quiet);
    p.good(".", &["new", "a"]);
    p.good("a", &["add", "base", "--git", &p.url("base")]);
    let lock = std::fs::read_to_string(p.0.join("a/opoka.lock")).unwrap();
    let hash = lock.lines().find_map(|l| l.strip_prefix("hash = \"")).unwrap().trim_end_matches('"').to_string();
    // Somebody edits the shelf.
    let on_shelf = p.0.join("shelf").join(&hash).join("src/lib.op");
    std::fs::write(&on_shelf, quiet.replace('1', "2")).unwrap();
    p.bad("a", &["check"], &["have been changed"]);
    std::fs::remove_dir_all(p.0.join("shelf")).unwrap();
    // Somebody moves the tag.
    lib("1.0.0", "unsafe = false\neffects = []\n", &quiet.replace('1', "3"));
    p.bad("a", &["fetch"], &["Somebody has changed a version"]);
    lib("1.0.0", "unsafe = false\neffects = []\n", quiet);
    p.good("a", &["fetch"]);
    p.good("a", &["check"]);
    // A new version wants more.
    lib("1.1.0", "unsafe = false\neffects = [\"io\"]\n", quiet);
    p.bad("a", &["update"], &["`base` 1.1.0 can do more than 1.0.0", "the effect `io`", "--accept base"]);
    p.good("a", &["check"]);
    p.write("a/opoka.toml", &std::fs::read_to_string(p.0.join("a/opoka.toml")).unwrap().replace("1.0.0", "1.1.0"));
    p.bad("a", &["fetch"], &["can do more"]);
    assert!(p.good("a", &["fetch", "--accept", "base"]).contains("base 1.0.0 -> 1.1.0: no unsafe code, only the effects io"));
    // The promise is kept by the compiler, whoever wrote the package.
    lib("1.1.1", "unsafe = false\neffects = [\"io\"]\n", "pub fn value() effects [alloc, trap] -> u32 {\n    let v: Vec[u32] = Vec.filled(1, 1);\n    return v[0];\n}\n");
    p.good("a", &["update"]);
    p.bad("a", &["check"], &["MOD-20", "has the effect `alloc`"]);
    let audit = p.good("a", &["audit"]);
    assert!(audit.contains("base 1.1.1") && audit.contains("only the effects io"), "{audit}");
}

#[test]
fn repositories_give_plain_files_only() {
    let p = Place::new("repositories");
    p.good(".", &["new", "a"]);
    p.write("base/opoka.toml", &manifest("base", "1.0.0", "library", SAFE));
    p.write("base/src/lib.op", "pub fn f() {\n}\n");
    // Settings of a repository that would change files, or run something.
    p.write("base/.gitattributes", "*.op filter=evil text eol=crlf ident\n");
    p.release("base", "1.0.0");
    let marker = p.0.join("ran");
    p.git("base", &["config", "filter.evil.smudge", &format!("touch {}", marker.display())]);
    p.good("a", &["add", "base", "--git", &p.url("base")]);
    assert!(p.good("a", &["check"]).starts_with("0 problems") && !marker.exists());
    p.bad("a", &["add", "wrong", "--git", &p.url("base")], &["is the package `base`, and not `wrong`"]);
    p.bad("a", &["add", "base", "--git", &p.url("nowhere")], &["cannot ask"]);
    p.bad("a", &["add", "base", "--git", "ext::sh -c id", "--version", "1.0.0"], &["not an address"]);
    p.write("base/opoka.toml", &manifest("base", "1.0.1", "library", "unsafe = false\n[dependencies]\nnear = { path = \"../near\" }\n"));
    p.release("base", "1.0.1");
    p.bad("a", &["update"], &["comes from a repository and depends on the path"]);
    p.write("base/opoka.toml", &manifest("base", "1.0.2", "library", SAFE));
    p.release("base", "1.0.9");
    p.bad("a", &["update"], &["has a manifest with version 1.0.2"]);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/etc/passwd", p.0.join("base/src/x.op")).unwrap();
        p.write("base/opoka.toml", &manifest("base", "1.1.0", "library", SAFE));
        p.release("base", "1.1.0");
        p.bad("a", &["update"], &["is a link"]);
    }
    assert!(Path::new(&p.0).join("a/opoka.lock").is_file());
}
