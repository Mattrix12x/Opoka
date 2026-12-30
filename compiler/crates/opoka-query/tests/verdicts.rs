//! The checker against the specification: every chapter example gets the verdict that it states, and
//! every example program is accepted.

use opoka_query::Build;
use opoka_syntax::check::{check, check_for};
use std::collections::BTreeSet;
use std::path::PathBuf;

fn specification() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../specification")
}

/// The codes that a program is reported with, as `CODE line: message`.
fn problems(text: &str) -> Vec<(String, String)> {
    problems_for(&Build::host(true), text)
}
/// The same for a program for some machine.
fn problems_for(build: &Build, text: &str) -> Vec<(String, String)> {
    let checked = check_for("example", text, build);
    let mut all = checked.diagnostics;
    all.extend(opoka_query::check(&[opoka_query::Input { path: "example", text, tree: &checked.tree }], build, |_| true, None).problems.remove("example").unwrap_or_default());
    opoka_types::drop_explained(&mut all);
    all.iter().map(|d| (d.code.to_string(), format!("{} {}: {}", d.code, 1 + text[..d.start].matches('\n').count(), d.message))).collect()
}

/// Examples whose verdict needs something that the compiler does not have yet: the chapter, the
/// number of the example's block in it, and what is missing.
const LATER: &[(&str, usize, &str)] = &[];

#[test]
fn chapter_examples_get_their_verdicts() {
    let mut wrong = Vec::new();
    let mut decided = 0;
    let mut files: Vec<PathBuf> = std::fs::read_dir(specification()).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "md")).collect();
    files.sort();
    for path in files {
        let chapter = path.file_name().unwrap().to_str().unwrap()[..2].to_string();
        let text = std::fs::read_to_string(&path).unwrap();
        for (i, block) in text.split("```opoka\n").skip(1).enumerate() {
            let code = block.split("```").next().unwrap();
            let verdict = code.lines().next().unwrap_or("");
            let want = match verdict.strip_prefix("// ") {
                Some("accepts") => None,
                Some(v) if v.starts_with("rejects: ") => Some(v["rejects: ".len()..].trim().to_string()),
                _ => continue,
            };
            let got = problems(code);
            let right = match &want {
                None => got.is_empty(),
                Some(rule) => !got.is_empty() && got.iter().all(|g| g.0 == *rule),
            };
            let later = LATER.iter().any(|x| x.0 == chapter && x.1 == i);
            decided += !later as usize;
            if right == later {
                let shown: Vec<&String> = got.iter().map(|g| &g.1).collect();
                wrong.push(format!("chapter {chapter}, block {i}, wants {want:?}, listed as later: {later}: {shown:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(decided >= 40, "only {decided} examples were decided");
}

#[test]
fn example_programs_are_accepted() {
    let mut seen = 0;
    for e in std::fs::read_dir(specification().join("examples")).unwrap() {
        let path = e.unwrap().path();
        let name = path.file_stem().unwrap().to_str().unwrap().to_string();
        if path.extension().is_none_or(|e| e != "op") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let got = problems(&text);
        seen += 1;
        assert!(got.is_empty(), "{name}: {got:?}");
    }
    assert_eq!(seen, 9);
}

/// Programs that break one rule each: the rule, a declaration that comes before, and the body of a
/// function.
#[test]
fn mistakes_are_found_and_named() {
    let around = "enum Shape {\n    circle(radius: u32),\n    square(u32),\n    empty,\n}\n\nstruct Point {\n    x: i32,\n    y: i32,\n}\n\n\
        enum Bad {\n    small,\n}\n\nfn parse(t: str) fails Bad -> u32 {\n    fail Bad.small;\n}\n\nfn twice[T: Copy](x: T) -> (T, T) {\n    return (x, x);\n}\n\n";
    let cases: &[(&str, &str)] = &[
        ("TYP-3", "let x: bool = \"yes\";"),
        ("TYP-3", "let x: &u32 = 5_u32;"),
        ("TYP-6", "let x: u32 = 5;\n    let y = -x;"),
        ("TYP-9", "let x = true & false;"),
        ("TYP-12", "let x: u8 = 256;"),
        ("TYP-12", "let x: i8 = -129;"),
        ("TYP-12", "let x: f64 = 1;"),
        ("TYP-15", "let p = Point(x: 1, y: 2);\n    let z = p.z;"),
        ("TYP-16", "let s = Shape.triangle;"),
        ("TYP-16", "let s = Shape.circle;"),
        ("TYP-24", "let p = Point(x: 1, y: 2);\n    let f = f\"{p}\";"),
        ("TYP-36", "let mut_ = twice(Buffer(n: 1));"),
        ("TYP-38", "let p = Point(x: 1, y: 2);\n    let same = p == p;"),
        ("TYP-38", "let x = 5;\n    let y = *x;"),
        ("TYP-38", "let x = \"a\" + \"b\";"),
        ("TYP-43", "let x: u8 = 1;\n    let y = u32(x);"),
        ("TYP-44", "let x: u32 = 1;\n    let y = u8.from(x);"),
        ("TYP-45", "let x: u8 = 1;\n    let y: u32 = 2;\n    let z = x + y;"),
        ("TYP-46", "let x = Option.none;"),
        ("TYP-47", "twice(Option.none);"),
        ("TYP-48", "let x = 5;\n    x.explode();"),
        ("TYP-49", "let (a, b) = 5;"),
        ("TYP-50", "let Option.some(x) = Option.some(1);"),
        ("TYP-50", "match Shape.empty {\n        Shape.circle(radius) => {\n        }\n        Shape.empty => {\n        }\n    }"),
        ("TYP-50", "match 5_u8 {\n        0..=9 => {\n        }\n        5 => {\n        }\n        _ => {\n        }\n    }"),
        ("TYP-51", "for x in 3 {\n    }"),
        ("MEM-10", "let x = 1;\n    x = 2;"),
        ("MEM-10", "let a = [1, 2];\n    a[0] = 3;"),
        ("SYN-12", "parse(\"a\", \"b\") catch _ => 0;"),
        ("SYN-15", "let f = fn (x: u32) -> u32 {\n    };"),
        ("SYN-35", "let p = Point(x: 1);"),
        ("SYN-35", "let p = Point(1, 2);"),
        ("SYN-40", "match Shape.empty {\n        empty => {\n        }\n    }"),
        ("SYN-43", "match Shape.empty {\n        Shape.circle(size: r) => {\n        }\n        _ => {\n        }\n    }"),
        ("ERR-3", "let x: u32 = parse(\"a\");"),
        ("ERR-4", "let x: u32 = try parse(\"a\");"),
        ("ERR-6", "let x: u32 = 5 catch _ => 0;"),
        ("ERR-8", "let x: u32 = 5 orelse 0;"),
        ("ERR-9", "twice(1);"),
        ("MOD-8", "let x = core.nothing.at_all;"),
    ];
    let mut wrong = Vec::new();
    for (rule, body) in cases {
        let text = format!("{around}struct Buffer {{\n    n: u32,\n}}\n\nfn f() {{\n    {body}\n}}\n");
        let got = problems(&text);
        if got.is_empty() || got.iter().any(|g| g.0 != *rule) {
            wrong.push(format!("{rule}: {body}\n    {:?}", got.iter().map(|g| &g.1).collect::<Vec<_>>()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What the rules about declarations find.
#[test]
fn declarations_are_held_to_their_rules() {
    let cases: &[(&str, &str)] = &[
        ("TYP-1", "struct Node {\n    next: Option[Node],\n}"),
        ("TYP-17", "use alloc.vec.Vec;\n\nunion U {\n    a: u32,\n    b: Vec[u8],\n}"),
        ("TYP-27", "@derive(Copy)\nlinear struct F {\n    a: u32,\n}"),
        ("TYP-28", "struct S {\n    text: Option[str],\n}"),
        ("TYP-29", "fn f(x: static u32) {\n}"),
        ("TYP-31", "linear struct F {\n    a: u32,\n}\n\nimpl Drop for F {\n    fn drop(&mut self) effects [] {\n    }\n}"),
        ("TYP-33", "trait A {\n}\n\ntrait B: A {\n}\n\nstruct S {\n}\n\nimpl B for S {\n}"),
        ("TYP-34", "struct S {\n}\n\nimpl Clone for S {\n}"),
        ("TYP-34", "struct S {\n}\n\nimpl PartialEq for S {\n    fn eq(&self, other: &u32) -> bool {\n        return true;\n    }\n}"),
        ("TYP-35", "impl u32 {\n    fn double(self) -> u32 {\n        return self * 2;\n    }\n}"),
        ("TYP-35", "impl Default for bool {\n    fn default() effects [] -> bool {\n        return true;\n    }\n}"),
        ("TYP-37", "struct S {\n}\n\nimpl Copy for S {\n}"),
        ("TYP-39", "struct A {\n}\n\n@derive(PartialEq)\nstruct B {\n    a: A,\n}"),
        ("TYP-41", "trait T {\n    fn make() -> u32;\n}\n\nfn f(x: &dyn T) {\n}"),
        ("TYP-41", "trait T {\n    fn get(&self) -> u32;\n}\n\nfn f(x: dyn T) {\n}"),
        ("TYP-41", "trait T {\n    fn get(&self) -> u32;\n}\n\nstruct S {\n    x: dyn T,\n}"),
        ("TYP-41", "trait T {\n    fn get(&self) -> u32;\n}\n\nfn f(x: Option[dyn T]) {\n}"),
        ("TYP-41", "trait T {\n    fn get(&self) -> u32;\n}\n\nfn f(x: (u32, dyn T)) {\n}"),
        ("TYP-41", "trait T {\n    fn get(&self) -> u32;\n}\n\nfn f(x: &dyn T) {\n    let y = *x;\n}"),
        ("TYP-41", "use alloc.boxed.Box;\n\ntrait T {\n    fn get(&self) -> u32;\n}\n\nfn f(x: Box[dyn T]) {\n    let y = x.into_inner();\n}"),
        ("TYP-41", "trait T {\n    fn get(&self) -> u32;\n}\n\nfn g[X](x: &X) {\n}\n\nfn f(x: &dyn T) {\n    g(x);\n}"),
        ("TYP-47", "fn f(x: Option) {\n}"),
        ("ERR-1", "ref struct E {\n    text: str,\n}\n\nfn f() fails E {\n}"),
        ("ERR-14", "enum E {\n    bad,\n}\n\nfn main() fails E {\n}"),
        ("MEM-20", "struct S {\n}\n\nfn f(s: &S) -> Option[&S] {\n    return Option.some(s);\n}"),
        ("MEM-34", "@layout(tag(u8))\nenum E {\n    @discriminant(300)\n    big,\n}"),
        ("MEM-36", "@layout(bits(u8))\nstruct B {\n    a: u3,\n    b: u4,\n}"),
        ("MOD-5", "use core.option.Nothing;"),
        ("MOD-11", "use core.fmt.Digits;"),
        ("MOD-12", "use alloc.vec.Vec;\n\nfn f(v: &Vec[u8]) -> usize {\n    return v.length;\n}"),
        ("CMP-2", "const M: u8 = 255;\nconst A: u8 = M + 1;"),
        ("TYP-6", "const A: u8 = 255 + 1;"),
        ("TYP-6", "fn f() -> i32 {\n    return 7 / (3 - 3);\n}"),
        ("TYP-6", "fn f(x: u32) -> u32 {\n    return x + (1 << 32);\n}"),
        ("TYP-6", "fn f() -> u32 {\n    return 3 - 4 + 5;\n}"),
        ("TYP-14", "fn f(a: [u8; 3]) -> u8 {\n    return a[3];\n}"),
        ("TYP-47", "use core.ptr.PtrMut;\n\nfn f() -> usize {\n    return PtrMut.from_address[u8](16).addr();\n}"),
        ("CMP-2", "fn half(n: u32) -> u32 {\n    return 100 / n;\n}\n\nstatic A: u32 = half(0);"),
        ("CMP-2", "const N: usize = size();\n\nfn size() -> usize {\n    let a: [u8; N] = [0; N];\n    return a.len();\n}"),
        ("CMP-4", "const N: u32 = spin();\n\nfn spin() -> u32 {\n    loop {\n    }\n}"),
        ("CMP-6", "use alloc.vec.Vec;\n\nconst V: Vec[u8] = Vec.new();"),
        ("CMP-6", "use core.ptr.Ptr;\n\nstruct A {\n    p: [Ptr[u8]; 2],\n}\n\nconst X: A = A(p: [Ptr.null(), Ptr.from(&7)]);"),
        ("CMP-3", "use core.ptr.Ptr;\n\nstatic A: u32 = 5;\nconst X: usize = Ptr.from(&A).addr();"),
        ("MEM-30", "use core.ptr.Ptr;\n\nstatic P: Ptr[u8] = Ptr.null();"),
        ("TYP-37", "use core.c;\n\nstruct A {\n    x: u8,\n}\n\nimpl c.Function for A {\n}"),
        ("TYP-36", "use core.c;\nuse core.ptr.Ptr;\n\nfn f(p: Ptr[c.Void]) effects [] -> Option[fn(u8)] {\n    return c.function_at(p);\n}"),
        ("CMP-7", "@cfg(windows)\nfn f() {\n}"),
        ("CMP-7", "@cfg(all(test, os(1)))\nfn f() {\n}"),
        ("MEM-37", "@align(3)\nstruct A {\n    x: u8,\n}"),
        ("MEM-37", "@align(2)\nstruct A {\n    x: u64,\n}"),
        ("CON-10", "fn f() effects [suspend] {\n}\n\nfn g() effects [suspend] {\n    f();\n}"),
        ("CON-10", "fn f() {\n}\n\nfn g() effects [suspend, trap] {\n    await f();\n}"),
        ("CON-10", "fn main() effects [suspend] {\n}"),
        ("CON-10", "@test\nfn f() effects [suspend] {\n}"),
        ("CON-10", "extern \"c\" fn f() effects [suspend] {\n}"),
        ("CON-25", "fn f(g: fn() effects [suspend]) effects [suspend] {\n    await g();\n}"),
        ("CON-25", "fn f(g: &fn() effects [suspend]) effects [suspend] {\n    await g();\n}"),
        ("CON-25", "struct A {\n    f: fn() effects [suspend],\n}\n\nfn f(a: &A) effects [suspend] {\n    await a.f();\n}"),
        ("CON-25", "fn f(n: u32) effects [suspend, trap] {\n    if n > 0 {\n        await f(n - 1);\n    }\n}"),
        ("CON-25", "fn f(n: u32) effects [suspend, trap] {\n    await g(n);\n}\n\nfn g(n: u32) effects [suspend, trap] {\n    if n > 0 {\n        await f(n - 1);\n    }\n}"),
        ("CON-26", "use std.sync.Mutex;\n\nfn g() effects [suspend] {\n}\n\nfn f(m: &Mutex[u32]) effects [block, suspend, trap] {\n    var x = m.lock();\n    await g();\n    *x += 1;\n}"),
        ("CON-26", "use std.sync.Mutex;\n\nfn g(n: u32) effects [suspend] {\n}\n\nfn f(m: &Mutex[u32]) effects [block, suspend] {\n    await g(*m.lock());\n}"),
        ("CON-26", "use std.sync.RwLock;\n\nfn g() effects [suspend] {\n}\n\nfn f(m: &RwLock[u32], c: bool) effects [block, suspend] {\n    let x = (1, Option.some(m.read()));\n    if c {\n        let _ = x;\n    }\n    await g();\n}"),
        ("CON-26", "use std.sync.RwLock;\n\nfn g(n: u32) effects [suspend] {\n}\n\nfn f(m: &RwLock[u32]) effects [block, suspend, trap] {\n    let x = m.write();\n    let h = fn [x] () -> u32 {\n        return *x;\n    };\n    await g(h());\n}"),
        ("CON-26", "@must_not_suspend(\"it is a test\")\nstruct A {\n}\n\nfn f[F: FnOnce() effects [suspend]](g: F) effects [suspend] {\n    let a = A();\n    await g();\n}"),
        ("ATT-14", "@must_not_suspend(cold)\nstruct A {\n}"),
        ("ATT-2", "@must_not_suspend\nstruct A {\n}"),
        ("TYP-41", "trait T {\n    fn f(&self) effects [suspend];\n}\n\nfn g(x: &dyn T) effects [suspend] {\n    await x.f();\n}"),
        ("EFF-8", "use std.thread;\n\nfn f() effects [suspend] {\n}\n\nfn g() effects [alloc, trap] {\n    let _ = thread.spawn(f);\n}"),
        ("EFF-8", "fn f(x: Option[u32]) effects [suspend] -> Option[u32] {\n    return await x.map(fn (n: u32) effects [suspend] -> u32 {\n        return n;\n    });\n}"),
        ("TYP-25", "use core.sync.Atomic;\n\nfn f(a: &Atomic[f64]) {\n}"),
        ("TYP-25", "use core.sync.Atomic;\n\nfn f[T: Copy](a: &Atomic[T]) {\n}"),
        ("TYP-25", "use core.sync.Atomic;\n\nfn f() {\n    let a = Atomic.new(1.5);\n}"),
        ("CON-15", "use core.sync.Atomic;\nuse core.sync.Ordering;\n\nfn f(a: &Atomic[bool]) {\n    let _ = a.fetch_add_wrapping(true, Ordering.relaxed);\n}"),
        ("CON-16", "use core.sync.Atomic;\nuse core.sync.Ordering;\n\nfn f(a: &Atomic[u32]) -> u32 {\n    return a.compare_exchange(1, 2, Ordering.release, Ordering.release) catch e => e;\n}"),
        ("CON-17", "use core.atomic;\nuse core.sync.Ordering;\n\nfn f() {\n    atomic.fence(Ordering.relaxed);\n}"),
        ("HW-3", "fn f(a: u32) effects [io] {\n    unsafe(\"a test\") {\n        asm(\"mov {1}, 1\", in(reg) a);\n    }\n}"),
        ("HW-3", "fn f(a: u32) effects [io] {\n    unsafe(\"a test\") {\n        asm(\"nop\", in(xmm_reg) a);\n    }\n}"),
        ("HW-3", "fn f(a: u32) effects [io] {\n    unsafe(\"a test\") {\n        asm(\"nop\", in(\"r99\") a);\n    }\n}"),
        ("HW-3", "fn f(a: bool) effects [io] {\n    unsafe(\"a test\") {\n        asm(\"nop\", in(reg) a);\n    }\n}"),
        ("HW-3", "fn f(a: u32) effects [io] {\n    unsafe(\"a test\") {\n        asm(\"nop\", in(reg, reg) a);\n    }\n}"),
        ("HW-3", "fn f() effects [io] {\n    unsafe(\"a test\") {\n        asm(\"nop\", in(reg));\n    }\n}"),
        ("HW-3", "fn f() effects [io] {\n    unsafe(\"a test\") {\n        asm(\"nop\", options(fast));\n    }\n}"),
        ("HW-3", "fn f() {\n    unsafe(\"a test\") {\n        asm(\"nop\", options(pure, nomem));\n    }\n}"),
        ("EFF-6", "fn f() {\n    unsafe(\"a test\") {\n        asm(\"nop\");\n    }\n}"),
        ("MEM-10", "fn f(a: u32) effects [io] {\n    unsafe(\"a test\") {\n        asm(\"nop\", out(reg) a);\n    }\n}"),
        ("HW-1", "use core.mem.Volatile;\n\nfn f(a: &Volatile[bool]) {\n}"),
        ("HW-1", "use core.mem.Volatile;\n\nfn f(a: &Volatile[u128]) {\n}"),
        ("CON-16", "use core.sync.Atomic;\nuse core.sync.Ordering;\n\nfn f(a: &Atomic[u32], o: Ordering) -> u32 {\n    return a.load(o);\n}"),
        ("ATT-7", "@interrupt\nfn f(a: u32) effects [] {\n}"),
        ("ATT-7", "@interrupt\nfn f() effects [] -> u32 {\n    return 1;\n}"),
        ("ATT-7", "@interrupt\nfn f() effects [] {\n}\n\nfn g() effects [] {\n    f();\n}"),
        ("ATT-7", "@interrupt\nfn f() effects [] {\n}\n\nfn g() effects [] {\n    let h: fn() effects [] = f;\n    h();\n}"),
        ("ATT-7", "@interrupt\nfn f[T]() effects [] {\n}"),
        ("ATT-8", "@entry\nfn f() effects [] -> never {\n    loop {\n    }\n}"),
        ("ATT-9", "@section(\"\")\nfn f() {\n}"),
        ("ATT-9", "@section(\"a\\\"b\")\nstatic A: u32 = 1;"),
        ("ATT-9", "@section(\"a\")\nfn f[T](x: &T) {\n}"),
        ("ATT-13", "@naked\nfn f() effects [io] {\n    unsafe(\"a test\") {\n        asm(\"ret\", options(noreturn));\n    }\n}"),
        ("ATT-13", "@naked\nextern \"c\" fn f() effects [io] {\n    unsafe(\"a test\") {\n        asm(\"ret\");\n    }\n}"),
        ("ATT-13", "@naked\nextern \"c\" fn f(a: u32) effects [io] {\n    unsafe(\"a test\") {\n        asm(\"ret\", in(reg) a, options(noreturn));\n    }\n}"),
        ("ATT-13", "@naked\nextern \"c\" fn f() effects [io] {\n}"),
        ("HW-3", "fn f(a: u32) effects [io] {\n    unsafe(\"a test\") {\n        asm(\"nop\", in(sym) a);\n    }\n}"),
        ("HW-3", "fn f() effects [io] {\n    unsafe(\"a test\") {\n        asm(\"nop\", out(sym) f);\n    }\n}"),
        ("HW-3", "fn f() effects [io] {\n    unsafe(\"a test\") {\n        asm(\"# {0:e}\", in(sym) f);\n    }\n}"),
        ("MOD-17", "fn main() -> u32 {\n    return 0;\n}"),
        ("FFI-2", "extern \"c\" {\n    fn f(a: [u8; 4]) effects [];\n}"),
        ("FFI-2", "extern \"c\" {\n    fn f(a: (u8, u8)) effects [];\n}"),
        ("FFI-2", "struct S {\n    a: u8,\n}\n\nextern \"c\" {\n    fn f(a: S) effects [];\n}"),
        ("FFI-2", "@layout(c)\nstruct S {\n    a: Option[u8],\n}\n\nextern \"c\" {\n    fn f() effects [] -> S;\n}"),
        ("FFI-2", "@layout(tag(u8))\nenum E {\n    a(u8, u32),\n    b,\n}\n\nextern \"c\" fn f(e: E) effects [] {\n}"),
        ("FFI-2", "extern \"c\" fn f(c: char) effects [] {\n}"),
        ("FFI-2", "extern \"c\" {\n    fn f(a: u32, ...) effects [];\n}\n\nfn g(t: str) effects [] {\n    unsafe(\"a test\") {\n        f(1, t);\n    }\n}"),
        ("FFI-2", "extern \"c\" {\n    static A: static str;\n}"),
        ("FFI-2", "extern \"c\" {\n    static A: [char; 4];\n}"),
        ("FFI-2", "@export(\"a\")\npub static A: (u32, u32) = (1, 2);"),
        ("ATT-6", "@export(\"f\")\npub fn f(a: u32) -> u32 {\n    return a;\n}"),
        ("ATT-6", "@export(\"f\")\npub extern \"c\" fn f[T](a: core.ptr.Ptr[T]) effects [] {\n}"),
        ("ATT-6", "@export(\"\")\npub extern \"c\" fn f() effects [] {\n}"),
        ("ATT-6", "extern \"c\" {\n    @link_name(\"a b\")\n    fn f() effects [];\n}"),
        ("ATT-6", "@link_name(\"g\")\npub extern \"c\" fn f() effects [] {\n}"),
        ("FFI-4", "extern \"c\" fn f() effects [] {\n}\n\nfn g() effects [] {\n    let h: extern \"c\" fn() effects [] = f;\n    h();\n}"),
        ("FFI-7", "extern \"c\" {\n    fn f(...) effects [];\n}"),
        ("FFI-7", "extern \"c\" {\n    fn f(..., a: u32) effects [];\n}"),
        ("FFI-7", "fn f(a: u32, ...) effects [] {\n}"),
        ("FFI-7", "pub extern \"c\" fn f(a: u32, ...) effects [] {\n}"),
        ("FFI-7", "extern \"c\" {\n    fn f(a: u32, ...) effects [];\n}\n\nfn g(a: i16) effects [] {\n    unsafe(\"a test\") {\n        f(1, 2, a);\n    }\n}"),
        ("FFI-7", "extern \"c\" {\n    fn f(a: u32, ...) effects [];\n}\n\nfn g() effects [] {\n    let h: extern \"c\" fn(u32) effects [] = f;\n}"),
        ("SYN-12", "extern \"c\" {\n    fn f(a: u32, ...) effects [];\n}\n\nfn g() effects [] {\n    unsafe(\"a test\") {\n        f();\n    }\n}"),
        ("SYN-46", "struct HTTPServer {\n}"),
        ("SYN-46", "struct TT {\n}"),
        ("TYP-3", "ref struct S {\n    a: str,\n}\n\nfn f(t: str) effects [] -> static S {\n    return S(a: t);\n}"),
        ("TYP-39", "@derive(Copy, Clone, PartialEq)\nunion U {\n    a: u8,\n    b: i8,\n}"),
        ("TYP-39", "@derive(Clone)\nunion U {\n    a: u8,\n    b: i8,\n}"),
        ("TYP-39", "@derive(Default)\nunion U {\n    a: u8,\n    b: i8,\n}"),
        ("MEM-36", "@layout(bits(u8))\nstruct B {\n    a: u3,\n    b: u5,\n}\n\nfn f(x: &B) effects [] -> u3 {\n    let B(a: a, b: _) = x;\n    return *a;\n}"),
        ("MEM-35", "@layout(packed)\nstruct P {\n    a: u8,\n    b: (u8, u32),\n}\n\nfn f(x: &P) effects [] -> u32 {\n    match x {\n        P(a: _, b: (_, y)) => { return *y; }\n    }\n}"),
        ("MEM-36", "@layout(bits(u8))\nstruct B {\n    a: u3,\n    b: u5,\n}\n\nfn f(x: &B) effects [] -> &u3 in x {\n    return &x.a;\n}"),
        ("TYP-47", "fn f() -> Vec[u8] {\n    return Vec.default();\n}"),
        ("UNS-3", "unsafe fn f() effects []\n    safety \"x\"\n{\n}\n\nfn g() effects [] {\n    let h: fn() effects [] = f;\n}"),
        ("UNS-3", "struct S {\n}\n\nimpl core.alloc.Allocator for S {\n    fn allocate(&self, layout: core.alloc.Layout) fails core.alloc.AllocError effects [alloc] -> core.ptr.PtrMut[u8] {\n        fail core.alloc.AllocError();\n    }\n\n    unsafe fn deallocate(&self, ptr: core.ptr.PtrMut[u8], layout: core.alloc.Layout) effects []\n        safety \"none\"\n    {\n    }\n}"),
    ];
    let mut wrong = Vec::new();
    for (rule, text) in cases {
        let got = problems(&format!("{text}\n"));
        if got.is_empty() || got.iter().any(|g| g.0 != *rule) {
            wrong.push(format!("{rule}: {text}\n    {:?}", got.iter().map(|g| &g.1).collect::<Vec<_>>()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The rules for programs without an operating system, which are for such targets only.
#[test]
fn programs_without_a_system_are_held_to_their_rules() {
    let entry = "@entry\nfn start() effects [] -> never {\n    loop {\n    }\n}\n";
    let handler = "@trap_handler\nfn trapped(r: &core.trap.TrapReport) effects [io] -> never {\n    loop {\n    }\n}\n";
    let frame = "@interrupt\nfn f(frame: &mut core.arch.InterruptFrame) effects [] {\n    frame.x[3] = frame.elr;\n}\n";
    let error = "@interrupt\nfn f(frame: &mut core.arch.InterruptFrame, error: u64) effects [] {\n    frame.rax = error;\n}\n";
    let heap = "struct S {\n}\n\n@global_allocator\nstatic A: S = S();\n";
    for (target, want, text) in [
        ("aarch64-none", "", format!("{entry}\n{handler}\n{frame}")),
        ("x86_64-none", "", format!("{entry}\n{handler}\n{error}")),
        ("aarch64-none", "ATT-7", error.replace("frame.rax", "frame.x[0]")),
        ("aarch64-none", "MOD-5", format!("use std.io;\n\n{entry}")),
        ("x86_64-none", "ATT-8", format!("{entry}\n{}", entry.replace("start", "begin"))),
        ("x86_64-none", "ATT-8", entry.replace("start()", "start(a: u32)")),
        ("x86_64-none", "ATT-8", entry.replace("fn start", "unsafe fn start").replace("never {", "never\n    safety \"x\"\n{")),
        ("x86_64-none", "ATT-8", handler.replace("[io]", "[io, trap]")),
        ("x86_64-none", "ATT-8", handler.replace("&core.trap.TrapReport", "u32")),
        ("x86_64-none", "ATT-8", heap.to_string()),
    ] {
        let build = Build::new(opoka_target::Target::named(target).unwrap(), true);
        let got = problems_for(&build, &text);
        assert!(got.is_empty() == want.is_empty() && got.iter().all(|g| g.0 == want), "{target} {want}\n{text}\n{got:?}");
    }
}

/// Functions for processors that have something that others lack (UNS-7, ATT-10).
#[test]
fn features_of_processors_are_asked_for() {
    let fast = "@target_feature(\"avx2\")\nfn fast() effects [] -> u32 {\n    return 1;\n}\n";
    let run = |text: &str, target: &str, features: &str| {
        let mut build = Build::new(opoka_target::Target::named(target).unwrap(), true);
        features.split_whitespace().for_each(|f| build.features.add(build.target, f).unwrap());
        problems_for(&build, text)
    };
    let calls = |body: &str| format!("{fast}\nfn f() effects [] -> u32 {{\n    {body}\n}}\n");
    let asked = "if core.arch.has_feature(\"avx2\") {\n        unsafe(\"the processor has it\") {\n            return fast();\n        }\n    }\n    return 0;";
    for (want, text, features) in [
        ("", calls(asked), ""),
        ("UNS-7", calls("return fast();"), ""),
        // The whole build is for processors that have it, or for some that have even more.
        ("", calls("return fast();"), "avx2"),
        ("", calls("return fast();"), "avx512bw"),
        ("UNS-7", calls("return fast();"), "avx"),
        ("", format!("{fast}\n@target_feature(\"avx512f\")\nfn f() effects [] -> u32 {{\n    return fast();\n}}\n"), ""),
        ("UNS-7", format!("{fast}\n@target_feature(\"avx,popcnt\")\nfn f() effects [] -> u32 {{\n    return fast();\n}}\n"), ""),
        ("UNS-7", calls("let g: fn() effects [] -> u32 = fast;\n    return g();"), ""),
        ("UNS-7", calls("unsafe(\"a value lives longer than this\") {\n        let g: fn() effects [] -> u32 = fast;\n        return g();\n    }"), ""),
        ("", format!("{fast}\n@target_feature(\"avx2\")\nfn f() effects [] -> u32 {{\n    let g: fn() effects [] -> u32 = fn () effects [] -> u32 {{\n        return fast();\n    }};\n    return g();\n}}\n"), ""),
        ("ATT-10", fast.replace("avx2", "mmx3"), ""),
        ("ATT-10", fast.replace("avx2", "lse"), ""),
        ("ATT-10", format!("@test\n{}", fast.replace(" -> u32", "").replace("return 1;", "")), ""),
        ("", format!("@test\n{}", fast.replace(" -> u32", "").replace("return 1;", "")), "avx2"),
        ("ATT-10", "trait A {\n    fn f(&self) effects [];\n}\n\nimpl A for u32 {\n    @target_feature(\"avx2\")\n    fn f(&self) effects [] {\n    }\n}\n".into(), ""),
        ("ATT-10", calls("let name: static str = \"avx2\";\n    return core.arch.has_feature(name) ? 1 : 0;"), ""),
        ("ATT-10", calls("return core.arch.has_feature(\"avx3\") ? 1 : 0;"), ""),
        // Another kind of processor has it, so it is not there.
        ("", calls("return core.arch.has_feature(\"lse\") ? 1 : 0;"), ""),
        ("CMP-3", "const FAST: bool = core.arch.has_feature(\"avx2\");\n".into(), ""),
        ("", "const FAST: bool = core.arch.has_feature(\"avx2\");\n".into(), "avx2"),
        ("", "@cfg(target_feature(\"avx2\"))\nconst A: u32 = 1;\n\n@cfg(none(target_feature(\"avx2\")))\nconst A: u32 = 2;\n".into(), "avx2"),
    ] {
        let got = run(&text, "x86_64-linux", features);
        assert!(got.is_empty() == want.is_empty() && got.iter().all(|g| g.0 == want), "{want} with {features:?}\n{text}\n{got:?}");
    }
    let got = run(fast, "x86_64-kernel", "");
    assert!(matches!(&got[..], [(code, said)] if code == "ATT-10" && said.ends_with("`avx2` uses registers for vectors, and code for x86_64-kernel leaves those alone")), "{got:?}");
}

/// What the compiler knows while it compiles has no effects.
/// What hints about unknown names say of the library is true.
#[test]
fn hints_know_the_library() {
    for path in opoka_syntax::undefined::library() {
        let found = problems(&format!("use {path};\n"));
        assert!(found.is_empty(), "{path}: {found:?}");
    }
    assert_eq!(problems("use std.sync.Nothing;\n").first().map(|p| p.0.as_str()), Some("MOD-5"));
}

#[test]
fn literals_are_calculated_at_once() {
    let text = "fn f(a: [u8; 4], x: u64) effects [] -> u64 {\n    let size: u64 = 4 * 1024 - 1;\n    let top: i8 = -(1 << 6) - 64;\n    \
        return u64.from(a[3] ^ a[(1 << 2) - 4]) ^ size ^ (x >> (60 + 3)) ^ (x / (2 * 5)) ^ u64.truncate(top) ^ f64.from_bits(0x3ff0_0000_0000_0000).to_bits();\n}\n";
    assert_eq!(problems(text), []);
}

/// Checking damaged programs reports problems and never crashes.
#[test]
fn damaged_programs_do_not_crash_the_checker() {
    let mut texts: Vec<String> = Vec::new();
    for e in std::fs::read_dir(specification().join("examples")).unwrap() {
        let path = e.unwrap().path();
        if path.extension().is_some_and(|e| e == "op") {
            texts.push(std::fs::read_to_string(path).unwrap());
        }
    }
    let words: BTreeSet<&str> = texts.iter().flat_map(|t| t.split_whitespace()).collect();
    let words: Vec<&str> = words.into_iter().collect();
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut below = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    for _ in 0..400 {
        let text = &texts[below(texts.len())];
        let mut parts: Vec<&str> = text.split_inclusive(' ').collect();
        for _ in 0..1 + below(3) {
            let i = below(parts.len());
            match below(3) {
                0 => drop(parts.remove(i)),
                1 => parts.insert(i, words[below(words.len())]),
                _ => parts[i] = words[below(words.len())],
            }
        }
        problems(&parts.concat());
    }
}

/// Constants that functions calculate can be lengths, and a target chooses its declarations.
/// What the library needs, and what is close to it and wrong.
#[test]
fn programs_like_those_of_the_library() {
    let cases: [(&str, &str); 16] = [
        // A block may stand after `orelse`, and has to leave.
        ("", "use std.io;\n\nfn f(x: Option[u32]) effects [io] -> u32 {\n    return x orelse {\n        io.println(\"none\");\n        return 0;\n    };\n}"),
        ("ERR-8", "fn f(x: Option[u32]) -> u32 {\n    return x orelse {\n        let y: u32 = 1;\n    };\n}"),
        // A range can be of anything, and a loop goes over whole numbers.
        ("", "use core.range.Range;\n\nfn f(x: f64) effects [] -> bool {\n    let r: Range[f64] = 0.0..=1.0;\n    return x >= r.start and x <= r.end and r.inclusive;\n}"),
        ("TYP-51", "fn f() {\n    for x in 0.0..1.0 {\n    }\n}"),
        ("", "fn f(a: bool, b: bool) effects [] -> bool {\n    return a < b;\n}"),
        // The only implementation says what the argument of the trait is.
        ("", "trait To[T] {\n    fn to(self) effects [] -> T;\n}\n\nimpl To[u8] for u32 {\n    fn to(self) effects [] -> u8 {\n        return u8.truncate(self);\n    }\n}\n\nfn go[T, A: To[T]](a: A) -> T {\n    return a.to();\n}\n\nfn f(n: u32) -> u8 {\n    let x: u8 = go(n);\n    return x;\n}"),
        // A closure in a method can take `self` along.
        ("", "struct A {\n    n: u32,\n}\n\nimpl A {\n    fn more(&self, v: Span[u32]) -> bool {\n        return v.iter().all(fn [self] (x: &u32) -> bool {\n            return *x > self.n;\n        });\n    }\n}"),
        ("", "fn f(a: [u32; 5]) -> u32 {\n    return a[1..3][0];\n}"),
        // What a view shows can change, though the view cannot.
        ("", "fn f(v: SpanMut[u32]) {\n    v.sort();\n    v.swap(0, 1);\n}"),
        ("MEM-10", "fn f(v: SpanMut[u32], w: SpanMut[u32]) {\n    v = w;\n}"),
        // A static may own. Nothing destroys it.
        ("", "use alloc.vec.Vec;\nuse std.sync.Mutex;\n\nstatic ALL: Mutex[Vec[u8]] = Mutex.new(Vec.new());"),
        ("CMP-6", "use alloc.vec.Vec;\n\nconst ALL: Vec[u8] = Vec.new();"),
        // A copy of a static view borrows nothing.
        ("", "@derive(Clone)\nref struct A {\n    text: str,\n    name: static str,\n}\n\nfn f(a: &A) effects [alloc, trap] -> static str {\n    return a.clone().name;\n}"),
        ("", "use alloc.codec.Decode;\nuse alloc.codec.Encode;\n\n@derive(Encode, Decode)\n@encoded(kebab_case)\nenum E {\n    one_two(u32),\n    @encoded(\"3\")\n    three,\n}"),
        ("ATT-16", "use alloc.codec.Encode;\n\n@derive(Encode)\nenum E {\n    @encoded(skip)\n    three,\n}"),
        ("MOD-10", "fn f() effects [alloc, trap] -> u32 {\n    return u32.from_str_radix(\"ff\", 16) catch _ => 0;\n}"),
    ];
    for (code, text) in cases {
        let found: Vec<String> = problems(text).into_iter().map(|p| p.0).collect();
        let expected: Vec<&str> = if code.is_empty() { Vec::new() } else { vec![code] };
        assert_eq!(found, expected, "{text}");
    }
}

#[test]
fn compile_time_code_runs() {
    let text = "fn kib(n: usize) -> usize {\n    return n * 1024;\n}\n\nconst A: usize = kib(2) + 1;\nconst B: usize = A - 2049 + 3;\n\nstatic TABLE: [u8; B] = [7; B];\n\n\
        @cfg(pointer_width(64))\nconst WIDE: bool = true;\n\n@cfg(none(pointer_width(64)))\nconst WIDE: u8 = 0;\n\n\
        fn f(a: [u8; A]) -> u8 {\n    let same: [u8; 2049] = a;\n    let three: [u8; 3] = TABLE;\n    assert(WIDE);\n    return same[0] + three[2];\n}\n";
    assert_eq!(problems(text), []);
}

/// Modules that use each other are refused, each at the `use` that closes the circle.
#[test]
fn modules_use_each_other_in_one_direction() {
    let texts = [
        ("a", "use b.g;\n\npub fn f() {\n    g();\n}\n"),
        ("b", "use c.h;\n\npub fn g() {\n    h();\n}\n"),
        ("c", "pub fn h() {\n    a.f();\n}\n"),
        ("d", "use a.f;\n\npub fn i() {\n    f();\n}\n"),
    ];
    let trees: Vec<_> = texts.iter().map(|(name, text)| check(name, text)).collect();
    let inputs: Vec<_> = texts.iter().zip(&trees).map(|((path, text), t)| opoka_query::Input { path, text, tree: &t.tree }).collect();
    let found = opoka_query::check(&inputs, &opoka_query::Build::host(true), |_| true, None).problems;
    for (name, _) in texts {
        let codes: Vec<&str> = found.get(name).into_iter().flatten().map(|d| d.code).collect();
        assert_eq!(codes, if name == "d" { vec![] } else { vec!["MOD-6"] }, "{name}: {found:?}");
    }
}

/// What did not parse in one module makes no trouble in another one, and a wrong import is reported once.
#[test]
fn an_error_is_reported_where_it_is() {
    let faults = "@interrupt\nfn on_fault(x: bool) effects [io] {\n    let how: str = x ? \"a\" : x ? \"b\" : \"c\";\n}\n\npub fn name() -> u32 {\n    return 1 +;\n}\n\n\
        pub fn prepare() effects [io] {\n    var at: u64 = 0;\n    unsafe(\"it only calculates an address\") {\n        asm(\"lea {0}, [rip + {1}]\", out(reg) at, in(sym) on_fault);\n    }\n}\n";
    let main = "use console;\nuse kernel.faults;\n\nfn main() effects [io, trap] {\n    faults.prepare();\n    let x: u32 = faults.name();\n    console.write(x);\n}\n";
    let build = Build::host(true);
    let checked: Vec<_> = [("kernel", main), ("kernel.faults", faults)].into_iter().map(|(p, t)| (p, t, check_for(p, t, &build))).collect();
    let inputs: Vec<_> = checked.iter().map(|(path, text, c)| opoka_query::Input { path, text, tree: &c.tree }).collect();
    let mut found = opoka_query::check(&inputs, &build, |_| true, None).problems;
    let mut said = Vec::new();
    for (path, text, c) in &checked {
        let all = c.diagnostics.iter().cloned().chain(found.remove(*path).unwrap_or_default());
        said.extend(all.map(|d| format!("{path}:{} {}", 1 + text[..d.start].matches('\n').count(), d.code)));
    }
    said.sort();
    assert_eq!(said, ["kernel.faults:3 SYN-1", "kernel.faults:7 SYN-1", "kernel:1 MOD-5"]);
}
