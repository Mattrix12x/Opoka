//! The rules that a module's own tree decides (`form.rs`, `undefined.rs`).

mod common;

use opoka_syntax::check::check;

/// The codes reported for a text.
fn codes(text: &str) -> Vec<&'static str> {
    check("m", text).diagnostics.iter().map(|d| d.code).collect()
}

/// Every program breaks exactly the rule it is listed under.
#[test]
fn each_rule_is_reported_under_its_code() {
    let cases: &[(&str, &[&str])] = &[
        ("ATT-2", &[
            "@inline\nfn f() {\n}",
            "@fast\nfn f() {\n}",
            "@test(1)\nfn f() {\n}",
            "@derive(Clone)\nfn f() {\n}",
            "@cold\n@cold\nfn f() {\n}",
            "struct S {\n    @test\n    a: u8,\n}",
        ]),
        ("ATT-5", &["@test\nfn f(a: u8) {\n}", "@test\nfn f() -> u8 {\n    return 1;\n}"]),
        ("CTR-3", &[
            "fn f(result: u8) requires result > 0 {\n}",
            "fn f(a: u8) ensures result > 0 {\n}",
            "fn f(a: u8) -> u8 requires result > 0 {\n    return a;\n}",
        ]),
        ("CTR-4", &["fn f(a: u8) requires old(a) > 0 {\n}"]),
        ("CTR-7", &["struct S {\n}\ntrait T {\n    fn f(&self);\n}\nimpl T for S {\n    fn f(&self) requires true {\n    }\n}"]),
        ("EFF-1", &["fn f() effects [panic] {\n}", "fn f() effects [E] {\n}", "fn f(g: &fn() effects [write]) {\n}"]),
        ("EFF-12", &["struct S {\n}\nimpl Drop for S {\n    fn drop(&mut self) {\n    }\n}"]),
        ("EFF-19", &["@interrupt\nfn f() {\n}", "@interrupt\nfn f() effects [io, block] {\n}"]),
        ("ERR-4", &["fn g() {\n}\nfn f() {\n    try g();\n}", "fn g() -> u8 {\n    return 1;\n}\nconst A: u8 = try g();"]),
        ("ERR-9", &[
            "fn f(x: u8) {\n    x == 5;\n}",
            "fn f(x: u8) {\n    x + 1;\n}",
            "fn f(x: bool) {\n    not x;\n}",
            "fn f() {\n    \"text\";\n}",
            "fn f(x: bool) {\n    x ? 1 : 2;\n}",
        ]),
        ("FFI-1", &["extern \"c\" {\n    fn f() {\n    }\n}"]),
        ("LEX-10", &[
            "const A: u8 = 256_u8;",
            "const A: i8 = 128_i8;",
            "const A: i8 = -129_i8;",
            "const A: u8 = 1_u200;",
            "const A: u128 = 0x1_0000_0000_0000_0000_0000_0000_0000_0000;",
        ]),
        ("LEX-14", &["const A: char = '\\u{110000}';", "const A: char = '\\u{d800}';", "const A: static str = \"\\\\ \\xff\";"]),
        ("MEM-20", &[
            "fn f(a: &u8) -> &u8 {\n    return a;\n}",
            "fn f(a: str) -> str {\n    return a;\n}",
            "fn f(a: &u8) -> Option[&u8] {\n    return Option.some(a);\n}",
            "fn f(a: &u8) -> u8 in a {\n    return *a;\n}",
        ]),
        ("MOD-8", &[
            "fn f(a: u8) {\n    let a: u8 = 1;\n}",
            "fn f() {\n    let a: u8 = 1;\n    if true {\n        var a: u8 = 2;\n    }\n}",
            "fn f() {\n    for i in 0..3 {\n        for i in 0..3 {\n        }\n    }\n}",
            "fn f() {\n    let (a, a) = (1, 2);\n}",
            "fn f() -> u8 {\n    return missing;\n}",
            "fn f(a: Missing) {\n}",
            "fn f() {\n    Missing.new();\n}",
            "fn f() -> u8 {\n    return self;\n}",
        ]),
        ("SYN-5", &["struct S {\n}\npub impl S {\n}", "pub extern \"c\" {\n}"]),
        ("SYN-7", &["struct S {\n    _: u8,\n}"]),
        ("SYN-8", &["const A: u8;", "struct S {\n}\nimpl S {\n    const A: u8;\n}"]),
        ("SYN-11", &[
            "fn f(a: &u8) -> &u8 in *b {\n    return a;\n}",
            "fn f(a: Span[u8]) -> Span[u8] in *a {\n    return a;\n}",
            "ref struct R {\n    a: str,\n}\nimpl R {\n    fn f(self) -> str in *self {\n        return self.a;\n    }\n}",
        ]),
        ("SYN-11", &["fn f(a: &u8) -> &u8 in b {\n    return a;\n}", "fn f(a: &mut u8 in self) {\n}"]),
        ("SYN-12", &[
            "fn f(&self) {\n}",
            "fn f(a: u8, a: u8) {\n}",
            "struct S {\n}\nimpl S {\n    fn f(a: u8, &self) {\n    }\n}",
        ]),
        ("SYN-14", &["fn f();", "struct S {\n}\nimpl S {\n    fn f();\n}"]),
        ("SYN-17", &["fn f() {\n    f() = 1;\n}", "fn f(a: u8, b: u8) {\n    a + b = 1;\n}", "fn f() {\n    5 += 1;\n}"]),
        ("SYN-21", &["fn f() {\n    label a loop {\n    }\n    label a loop {\n    }\n}"]),
        ("SYN-22", &[
            "fn f() {\n    break;\n}",
            "fn f() {\n    loop {\n        break out;\n    }\n}",
            "fn f(e: u8) {\n    fail e;\n}",
            "fn f(a: Option[u8]) {\n    let b: u8 = a orelse continue;\n}",
        ]),
        ("SYN-23", &[
            "fn f() {\n    defer {\n        return;\n    }\n}",
            "fn f() {\n    loop {\n        defer {\n            break;\n        }\n    }\n}",
        ]),
        ("UNS-2", &["fn f() {\n    unsafe(\"\") {\n    }\n}"]),
        ("ATT-11", &["@inline(sometimes)\nfn f() {\n}", "@inline(\"never\")\nfn f() {\n}"]),
        ("SYN-25", &["fn f() {\n    asm(\"nop\");\n}", "fn f() {\n    unsafe(\"it does nothing\") {\n        asm(\"nop\", into(reg) 1);\n    }\n}"]),
        ("SYN-34", &["fn f(a: u8, b: u8) {\n    f(a, b: b);\n}"]),
        ("SYN-37", &[
            "fn f(a: u8) {\n    let g = fn () -> u8 { return a; };\n    g();\n}",
            "fn f() {\n    let g = fn [b] () { };\n    g();\n}",
        ]),
        ("SYN-41", &["fn f(x: Option[u8]) {\n    match x {\n        Option.some(a) | Option.none => {}\n    }\n}"]),
        ("SYN-42", &["fn f(x: u8) {\n    match x {\n        5..5 => {}\n        9..=1 => {}\n        _ => {}\n    }\n}"]),
        ("SYN-43", &["struct S {\n    a: u8,\n}\nfn f(s: S) {\n    let S(.., a) = s;\n}", "struct S {\n    a: u8,\n}\nfn f(s: S) {\n    let S(_: b) = s;\n}"]),
        ("CMP-7", &["@cfg(\"linux\")\nfn f() {\n}", "@cfg(5)\nfn f() {\n}", "@cfg(all(test, 5))\nfn f() {\n}", "@cfg(windows)\nfn f() {\n}"]),
        ("SYN-46", &[
            "struct point {\n}",
            "struct HTTPServer {\n}",
            "struct Http_Server {\n}",
            "fn readAll() {\n}",
            "const limit: u8 = 1;",
            "static Limit: u8 = 1;",
            "enum E {\n    BadDigit,\n}",
            "fn f(x: Option[u8]) {\n    match x {\n        Nothing => {}\n    }\n}",
        ]),
        ("TYP-28", &["struct S {\n    a: &u8,\n}", "struct S {\n    name: str,\n}", "enum E {\n    a(x: Span[u8]),\n}"]),
        ("UNS-1", &["unsafe fn f() {\n}", "fn f() safety \"x\" {\n}", "unsafe trait T {\n}", "unsafe fn f() safety \"\" {\n}"]),
        ("UNS-2", &["struct S {\n}\nunsafe(\"\") impl Send for S {\n}"]),
    ];
    let mut wrong = Vec::new();
    for (code, programs) in cases {
        for p in *programs {
            let found = codes(&format!("{p}\n"));
            if found.is_empty() || found.iter().any(|c| c != code) {
                wrong.push(format!("expected {code}, found {found:?} in\n{p}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// Programs that look like mistakes and are none.
#[test]
fn what_a_compiler_would_accept_is_accepted() {
    let programs = [
        // A module's own `Span` borrows nothing.
        "struct Span {\n    start: u32,\n}\nstruct Token {\n    at: Span,\n}\nfn f(t: Token) -> Span {\n    return t.at;\n}",
        "struct S {\n    name: static str,\n}\nref struct R {\n    name: str,\n}",
        "fn f(a: u8) {\n    if a > 0 {\n        let b: u8 = 1;\n    } else {\n        let b: u8 = 2;\n    }\n    let b: u8 = 3;\n}",
        // The names of a loop and a handler are not in scope in what comes before them.
        "fn g() fails u8 -> u8 {\n    return 1;\n}\nfn f() {\n    let e: u8 = g() catch e => 0;\n    for i in 0..e {\n    }\n    let i: u8 = 0;\n}",
        // A closure is a function of its own.
        "fn f(a: u8) {\n    loop {\n        let g = fn [a] (b: u8) fails u8 -> u8 { fail a; };\n        g(1) catch _ => 0;\n    }\n}",
        "fn f() {\n    defer {\n        loop {\n            break;\n        }\n    }\n}",
        "fn f() {\n    label a loop {\n        label b loop {\n            break a;\n        }\n        continue a;\n    }\n}",
        "const A: i8 = -128_i8;\nconst B: u128 = 0xffff_ffff_ffff_ffff_ffff_ffff_ffff_ffff_u128;\nconst C: u7 = 127_u7;",
        "trait T {\n    const A: u8;\n    fn f(&self);\n}\nextern \"c\" {\n    fn g(a: i32) -> i32;\n}",
        "struct S {\n}\nimpl[T: Ord] T for S {\n    fn f(&self, a: T) -> Self {\n        return Self();\n    }\n}\ntrait T {\n}",
        "fn f(a: u8) -> u8 requires a > 0 ensures result > old(a) {\n    return a + 1;\n}",
        "fn f(x: u8) {\n    match x {\n        'a'..='z' => {}\n        0..5 | 7 => {}\n        _ => {}\n    }\n}",
        // The first name of a path may be a package.
        "fn f() {\n    std.io.flush();\n    other_package.run();\n}",
        "fn f(a: &u8) -> static str {\n    return \"text\";\n}",
        "unsafe trait T safety \"x\" {\n    unsafe fn f(&self) safety \"y\";\n}\nstruct S {\n}\nunsafe(\"z\") impl T for S {\n    unsafe fn f(&self) {\n    }\n}",
        "ref struct R {\n    a: str,\n}\nimpl R {\n    fn f(&mut self, b: &R) -> str in [*self, *b] {\n        return self.a;\n    }\n}",
        "fn f() {\n    todo(\"decide\");\n    let x: u8 = todo();\n    todo() = x;\n}",
    ];
    for p in programs {
        let c = check("m", &format!("{p}\n"));
        assert!(c.is_ok(), "{:?} in\n{p}", c.diagnostics.iter().map(|d| (d.code, d.message.as_str())).collect::<Vec<_>>());
    }
}

/// In the specification, only the programs that show a mistake have diagnostics.
#[test]
fn the_specification_is_clean() {
    let mut clean = 0;
    for (name, text) in common::parsing_sources() {
        let found = codes(&text);
        // A chapter shows wrong programs too; each breaks the rule that its section explains.
        assert!(found.is_empty() || !name.starts_with("examples/"), "{name}: {found:?}");
        clean += found.is_empty() as usize;
    }
    assert!(clean >= 60, "only {clean} programs are clean");
}

/// A name declared in a part that did not parse is not reported as missing.
#[test]
fn broken_declarations_hide_no_names() {
    let c = check("m", "fn helper( {\n}\n\nfn f() {\n    helper();\n    other();\n}\n");
    let found: Vec<&str> = c.diagnostics.iter().map(|d| d.message.as_str()).collect();
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[1].contains("`other`"));
}

/// Addresses in diagnostics are those that edits take.
#[test]
fn diagnostics_name_the_node() {
    let c = check("m", "struct S {\n}\nimpl S {\n    fn f(&self) {\n        if true {\n            break;\n        }\n    }\n}\n");
    let d = &c.diagnostics[0];
    assert_eq!((d.decl.as_deref(), d.node.as_deref()), (Some("m.S.f"), Some("body/stmts[0]/then/stmts[0]")));
    let c = check("m", "struct S {\n}\nimpl S {\n    fn f(&self) -> u8 {\n        return missing;\n    }\n}\n");
    let d = &c.diagnostics[0];
    assert_eq!((d.decl.as_deref(), d.node.as_deref()), (Some("m.S.f"), Some("body/stmts[0]/value")));
}
