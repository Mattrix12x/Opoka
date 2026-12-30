//! LIR by itself: its text form, the rules that make it valid, and `promote`.

use opoka_lir::*;

fn read(text: &str) -> Module {
    match parse(text) {
        Ok(m) => m,
        Err(e) => panic!("{e}\n{text}"),
    }
}

/// A module that uses each operation in each form: what is written is read back, and written the same.
#[test]
fn text_and_back() {
    let text = include_str!("all.lir");
    let m = read(text);
    assert_eq!(verify(&m), []);
    let written = m.to_string();
    let again = read(&written);
    assert_eq!(m, again, "what was written is read as something else:\n{written}");
    assert_eq!(written, again.to_string());
    // The file itself is written the way the printer writes, except for what it can say shorter.
    for (a, b) in text.lines().zip(written.lines()) {
        assert_eq!(a, b);
    }
    assert_eq!(text.lines().count(), written.lines().count());
    // Each operation is there.
    let mut names = Vec::new();
    names.extend(Unary::ALL.iter().map(|k| k.name().to_string()));
    names.extend(Binary::ALL.iter().map(|k| k.name().to_string()));
    names.extend(Overflowing::ALL.iter().map(|k| k.name().to_string()));
    names.extend(Compare::ALL.iter().map(|k| format!("icmp.{}", k.name())));
    names.extend(FloatCompare::ALL.iter().map(|k| format!("fcmp.{}", k.name())));
    names.extend(Convert::ALL.iter().map(|k| k.name().to_string()));
    names.extend(Order::ALL.iter().map(|k| k.name().to_string()));
    names.extend(Update::ALL.iter().map(|k| format!("atomic.{}", k.name())));
    let words: std::collections::HashSet<&str> = text.split([' ', '\n', ',']).collect();
    let missing: Vec<_> = names.iter().filter(|n| !words.contains(n.as_str())).collect();
    assert!(missing.is_empty(), "{missing:?} are in no example");
}

/// Numbers with gaps, in any order, and comments: the same function.
#[test]
fn numbers_are_only_names() {
    let a = read("lir 1\nfn @f (v7: i32) -> i32 { // a comment\nb0:\n  jump b2\nb1:\n  return v100\nb2:\n  v100 = add i32 v7, v7\n  jump b1\n}\n");
    let b = read("lir 1\nfn @f (v0: i32) -> i32 {\nb0:\n  jump b2\nb1:\n  return v1\nb2:\n  v1 = add i32 v0, v0\n  jump b1\n}\n");
    assert_eq!(a, b);
    assert_eq!(verify(&a), []);
}

/// The example in the documentation is valid, and written as the printer writes.
#[test]
fn the_documented_example_is_real() {
    let text = include_str!("../../../../docs/IR.md").split("```lir\n").nth(1).and_then(|t| t.split("```").next()).expect("an example");
    let m = read(text);
    assert_eq!(verify(&m), []);
    assert_eq!(m.to_string(), text);
}

#[test]
fn texts_that_are_none() {
    for (text, at, what) in [
        ("lir 2\n", "1:5", "only version 1 is known"),
        ("lir 1\nfun", "2:1", "`file`, `data` or `fn` is expected here, and this is `fun`"),
        ("lir 1\nfn @f () {\nb0:\n  v0 = frobnicate i32 v1\n}", "4:8", "there is no operation `frobnicate`"),
        ("lir 1\nfn @f () {\nb0:\n  v0 = add i33 v1, v1\n}", "4:12", "there is no type `i33`"),
        ("lir 1\nfn @f () {\nb0:\n  v0 = add i32 v1, v1\n  return\n}", "4:16", "this value is defined nowhere"),
        ("lir 1\nfn @f () {\nb0:\n  v0 = int i32 1\n  v0 = int i32 2\n  return\n}", "5:3", "this value is defined twice"),
        ("lir 1\nfn @f () {\nb0:\n  v0 = int i8 256\n  return\n}", "4:15", "no `i8` is 256"),
        ("lir 1\nfn @f () {\nb0:\n  v0 = int i8 -129\n  return\n}", "4:15", "no `i8` is -129"),
        ("lir 1\nfn @f (v0: i64) {\nb0:\n  v1 = add i32 v0, v0\n  return\n}", "4:16", "this value is an `i64`, and not an `i32`"),
        ("lir 1\nfn @f () {\nb0:\n  int i32 1\n  return\n}", "4:3", "this gives 1 results, and 0 are named"),
        ("lir 1\nfn @f () {\nb0:\n  call @g()\n  return\n}", "4:8", "no function is called `@g`"),
        ("lir 1\nfn @f () {\nb0:\n  v0 = load i8 @g\n  return\n}", "4:16", "no data is called `@g`"),
        ("lir 1\nfn @f (v0: ptr, v1: i32) {\nb0:\n  store i32 v1, v0 unwritten\n  return\n}", "4:20", "there is no operation `unwritten`"),
        ("lir 1\nfn @f () {\nb1:\n  return\n}", "3:1", "the next block is `b0`"),
        ("lir 1\nfn @f () {\n}", "3:1", "a body has at least one block"),
        ("lir 1\nfn @f () {\nb0:\n  return\n", "5:1", "a block is expected here, and this is the end"),
        ("lir 1\nfn import @f ()\nfn @f () {\nb0:\n  return\n}", "3:4", "`@f` is declared twice"),
        ("lir 1\nfn @f (i32) {\nb0:\n  return\n}", "2:13", "the parameters of a function with a body have names: `v0: i32`"),
        ("lir 1\ndata @d align 1 = \"abc", "2:19", "this text has no end"),
        ("lir 1\ntarget \"aarch64-linux\"\nfn @f () with \"avx\"\n", "3:15", "aarch64 has no feature `avx`; it can have lse, crc, aes, sha2, sha3, rdm, dotprod, fp16, i8mm, bf16, rcpc, paca, bti, sve, sve2"),
        ("lir 1\ntarget \"x86_64-kernel\"\nfn @f () with \"avx\"\n", "3:15", "`avx` uses registers for vectors, and code for x86_64-kernel leaves those alone"),
        ("lir 1\nfn @f () {\nb0:\n  fence strong\n  return\n}", "4:9", "there is no order `strong`"),
        ("lir 1\nfn @f () ?", "2:10", "this character has no meaning here"),
        ("lir 1\nfn @f () {\nb0:\n  return !3:4\n}", "4:13", "the function has no file, so a position needs one in front: `!FILE:LINE:COLUMN`"),
        ("lir 1\ndata @d align 1 = zero 1073741825", "2:24", "a number of zeros is a number from 0 to 1073741824"),
        ("lir 1\ndata @d align 1 = zero 9, zero 1073741816", "2:32", "a number of zeros is a number from 0 to 1073741815"),
        // A function that is called above its declaration, which is wrong or cut off.
        ("lir 1\nfn @f () {\nb0:\n  call @g()\n  return\n}\nfn @g", "7:6", "`(` is expected here, and this is the end"),
        ("lir 1\nfn @f () {\nb0:\n  call @g()\n  return\n}\nfn @g (i32, v0", "7:15", "`:` is expected here, and this is the end"),
        ("lir 1\nfn @f () {\nb0:\n  call @g()\n  return\n}\nfn @g\nfn @h () -> i32 {}", "8:1", "`(` is expected here, and this is `fn`"),
        ("lir 1\nfn @f () {\nb0:\n  v0 = call @g()\n  return\n}\nfn @g \"g\" in 0:x () -> i32", "7:16", "a line is expected here, and this is `x`"),
    ] {
        let e = parse(text).expect_err(text);
        assert_eq!((format!("{}:{}", e.line, e.column).as_str(), e.message.as_str()), (at, what), "{text}");
    }
}

/// Twenty thousand functions, each of which calls the next one, take no longer than their length says.
#[test]
fn long_texts_are_read_in_time() {
    let n = 20_000;
    let mut text = String::from("lir 1\n");
    for i in 0..n {
        text += &format!("fn @f{i} \"f{i}\" in 0:1 (v0: i64) -> i64 {{\nb0:\n  v1 = call @f{}(v0)\n  return v1\n}}\n", (i + 1) % n);
    }
    let start = std::time::Instant::now();
    let m = read(&text.replacen("\n", "\nfile \"f\"\n", 1));
    assert_eq!(verify(&m), []);
    assert!(start.elapsed().as_secs() < 20, "this took {:?}", start.elapsed());
}

/// For each rule, modules that break it, and only it. `F(..)` stands for a function around the text.
#[test]
fn rules() {
    let around = |body: &str| format!("lir 1\ndata @d align 8 = zero 16\nfn import @g (i32) -> i64\nfn @f (v0: i32, v1: ptr, v2: i8, v3: i64, v4: f64) -> i32 {{\n  slot s0 16 align 8\nb0:\n{body}\n}}\n");
    let mut count = 0;
    let mut case = |rule: u8, text: String, what: &str| {
        let m = read(&text);
        let found = verify(&m);
        assert!(!found.is_empty(), "nothing is found in\n{text}");
        assert!(found.iter().all(|x| x.rule == rule), "{found:?}, and rule {rule} was expected in\n{text}");
        assert!(found.iter().any(|x| x.what == what), "{found:?} for\n{text}");
        count += 1;
    };
    assert_eq!(verify(&read(&around("  return v0"))), []);
    // Text can only name values, functions and data that exist.
    case(1, around("  jump b7"), "there is no block b7");
    case(1, around("  v5 = load i8 s3\n  return v0"), "there is no slot s3");
    case(1, "lir 1\nfn @f in 2:1 () {\nb0:\n  return\n}\n".into(), "there is no file 2");

    case(1, "lir 1\nfile \"f\"\nfn @f () may [] {\nb0:\n  pause !1:3:4\n  return\n}\n".into(), "there is no file 1");
    case(2, around("  v5 = add i32 v6, v0\n  v6 = add i32 v5, v0\n  return v0"), "v6 is used where it need not be defined");
    case(2, around("  br v2, b1, b2\nb1:\n  v5 = int i32 1\n  jump b2\nb2:\n  return v5"), "v5 is used where it need not be defined");
    case(2, around("  jump b1\nb1:\n  v5 = add i32 v6, v0\n  jump b2\nb2:\n  v6 = add i32 v5, v0\n  jump b1"), "v6 is used where it need not be defined");

    case(3, around("  v5 = fadd i32 v0, v0\n  return v0"), "this does not work with an i32");
    case(3, around("  v5 = add i32 v0, v3\n  return v0"), "v3 is an i64, and must be an i32");
    case(3, around("  v5 = add ptr v1, v1\n  return v0"), "this does not work with an ptr");
    case(3, around("  v5 = popcnt f64 v4\n  return v0"), "this does not work with an f64");
    case(3, around("  v5, v6 = sadd.over f64 v4, v4\n  return v0"), "this does not work with an f64");
    case(3, around("  v5 = icmp.eq i64 v3, v0\n  return v0"), "v0 is an i32, and must be an i64");
    case(3, around("  v5 = fcmp.lt i64 v3, v3\n  return v0"), "this does not work with an i64");
    case(3, around("  v5 = select i32 v0, v0, v0\n  return v0"), "v0 is an i32, and must be an i8");
    case(3, around("  v5 = reduce i64 v0\n  return v0"), "`reduce` does not make an i64 from an i32");
    case(3, around("  v5 = sext i32 v0\n  return v0"), "`sext` does not make an i32 from an i32");
    case(3, around("  v5 = bits i32 v4\n  return v0"), "`bits` does not make an i32 from an f64");
    case(3, around("  v5 = bits i64 v1\n  return v0"), "`bits` does not make an i64 from an ptr");
    case(3, around("  v5 = ptr.to.int i32 v1\n  return v0"), "`ptr.to.int` does not make an i32 from an ptr");
    case(3, around("  v5 = float.to.sint i32 v0\n  return v0"), "`float.to.sint` does not make an i32 from an i32");
    case(3, around("  v5 = space ptr v1\n  return v0"), "`space` does not make an ptr from an ptr");
    case(3, around("  v5 = offset v3, v3 * 4\n  return v0"), "v3 is an i64, and must be a pointer");
    case(3, around("  v5 = offset v1, v0 * 4\n  return v0"), "v0 is an i32, and must be an i64");
    case(3, around("  v5 = load i32 v0\n  return v0"), "v0 is an i32, and must be a pointer");
    case(3, around("  copy v1, v1, v0 align 1\n  return v0"), "v0 is an i32, and must be an i64");
    case(3, around("  fill v1, v0, v3 align 1\n  return v0"), "v0 is an i32, and must be an i8");
    case(3, around("  br v0, b0, b1\nb1:\n  return v0").replace("br v0, b0", "br v0, b1"), "v0 is an i32, and must be an i8");
    case(3, around("  switch f64 v4, b1 []\nb1:\n  return v0"), "a switch is over integers, and v4 is an f64");
    case(3, around("  v5 = splat i32x3 v0\n  return v0"), "no vector has 3 lanes");
    case(3, around("  v5 = splat i32x4 v0\n  v6 = lane v5, 4\n  return v0"), "there is no lane 4");
    case(3, around("  v5 = lane v0, 0\n  return v0"), "this does not work with an i32");
    case(3, around("  v5 = splat i32x4 v0\n  v6 = shuffle v5, v5 [0, 8]\n  return v0"), "there is no such lane");
    case(3, around("  v5 = splat i32x4 v0\n  v6 = sdiv i32x4 v5, v5\n  return v0"), "this does not work with an i32x4");
    case(3, around("  v5 = addr v1\n  v6 = addr v5\n  v7 = call v0() as () -> i32\n  return v0"), "v0 is an i32, and must be an ptr");

    case(3, "lir 1\ntarget \"x86_64-kernel\"\nfn @f (v0: i32) {\nb0:\n  v1 = splat i32x4 v0\n  return\n}\n".into(), "code for x86_64-kernel has no floats and no vectors");
    case(4, around("  br v2, b0, b1\nb1:\n  return v0").replace("(v0: i32, v1: ptr, v2: i8, v3: i64, v4: f64)", "(v0: i32, v2: i8)").replace("b0, b1\n", "b0(v0, v2), b1\n"), "nothing may lead to the first block");
    case(4, around("  jump b1(v3)\nb1(v5: i32):\n  return v0"), "b1 does not take these values");
    case(4, around("  jump b1\nb1(v5: i32):\n  return v0"), "b1 does not take these values");
    case(4, around("  switch i8 v2, b1 [3: b1, 3: b1]\nb1:\n  return v0"), "the case 3 is there twice, or no i8");

    case(5, around("  return"), "these are not the results of the function");
    case(5, around("  return v3"), "these are not the results of the function");
    case(5, around("  v5 = call @g(v3)\n  return v0"), "the function does not take these values");
    case(5, around("  v5 = call @g()\n  return v0"), "the function does not take these values");
    case(5, around("  v5 = call v1(v0) as (i32, i32) -> i32\n  return v0"), "the function does not take these values");
    case(5, "lir 1\nfn @f () noreturn {\nb0:\n  return\n}\n".into(), "the function never returns, and this returns");

    case(6, around("  v5 = load i32 v1 align 3\n  return v0"), "the alignment 3 is no power of two");
    case(6, around("  copy v1, v1, v3 align 0\n  return v0"), "the alignment 0 is no power of two");
    case(6, around("  v5 = load i64 s0+9\n  return v0"), "this is outside of slot s0");
    case(6, around("  store i64 v3, s0-1\n  return v0"), "this is outside of slot s0");
    case(6, around("  v5 = addr s0+17\n  return v0"), "this is outside of slot s0");
    case(6, around("  v5 = load i64 @d+12\n  return v0"), "this is outside of `@d`");
    case(6, around("  store i64 v3, @d\n  return v0"), "`@d` cannot be written");
    case(6, around("  store i64 v3, v1 constant\n  return v0"), "only a load can say what is in memory");
    case(6, around("  v5 = atomic.load f64 v1 seq_cst\n  return v0"), "no atomic access has the type f64");
    case(6, around("  v5 = atomic.load i128 v1 seq_cst\n  return v0"), "no atomic access has the type i128");
    case(6, around("  v5 = atomic.load i32 v1 release\n  return v0"), "a load cannot be `release`");
    case(6, around("  atomic.store i32 v0, v1 acquire\n  return v0"), "a store cannot be `acquire`");
    case(6, around("  v5 = atomic.cas i32 v1, v0, v0 seq_cst, release\n  return v0"), "a failure only loads, and cannot be `release`");
    case(6, around("  fence relaxed\n  return v0"), "a relaxed fence orders nothing");
    case(6, "lir 1\nfn @f () {\n  slot s0 8 align 6\nb0:\n  return\n}\n".into(), "slot s0 has no possible size or alignment");

    case(7, around("  v5 = load i8 v1 range 5..300\n  return v0"), "no i8 has the range 5..300");
    case(7, around("  v5 = load i8 v1 range 5..3\n  return v0"), "no i8 has the range 5..3");
    case(7, around("  v5 = load f64 v1 range 0..1\n  return v0"), "no f64 has the range 0..1");
    case(7, "lir 1\nfn import @f (i32 nonnull)\n".into(), "an i32 is no pointer, and has facts about one");
    case(7, "lir 1\nfn import @f (ptr align 12)\n".into(), "the alignment 12 is no power of two");
    case(7, "lir 1\nfn import @f (i32 zext)\n".into(), "an i32 is not extended here");
    case(7, "lir 1\nfn import @f c (i64 sext)\n".into(), "an i64 is not extended here");
    for p in ["(ptr copied bytes 16 align 8)", "c (ptr copied align 8)", "c (ptr copied bytes 12 align 4)", "c (ptr copied bytes 64 align 32)"] {
        case(7, format!("lir 1\nfn import @f {p}\n"), "only C copies values to the stack, 8 bytes at a time and aligned to 8 or 16");
    }
    case(7, "lir 1\nfn import @f (i32, ...)\n".into(), "only a function of C takes more than it names");
    case(5, "lir 1\nfn import @f c (i32, ...)\nfn @g (v0: i32) {\nb0:\n  call @f(v0, v0)\n  return\n}\n".into(), "the function does not take these values");
    case(9, "lir 1\nfn @f c (v0: i32, ...) {\nb0:\n  return\n}\n".into(), "`@f` has a body, which cannot name all of its parameters");
    case(7, "lir 1\nfn import @f c (ptr result)\n".into(), "only a function of C gets an address for its result, whose size is known");
    for p in ["(i32, ptr result bytes 24 align 8)", "(ptr result bytes 24 align 8) -> i32", "() -> ptr result bytes 24 align 8"] {
        case(7, format!("lir 1\nfn import @f c {p}\n"), "the address for a result is the first parameter, and there are no other results");
    }

    case(8, around("  asm \"{1}\" [reg in v0]\n  return v0"), "there is no operand 1");
    case(8, around("  asm \"{0\" [reg in v0]\n  return v0"), "a brace in the template has no partner");
    case(8, around("  asm \"{x}\" [reg in v0]\n  return v0"), "`{x}` is no operand");
    case(8, around("  asm \"\" [reg]\n  return v0"), "operand 0 takes and gives nothing");
    case(8, around("  asm \"\" [reg in v0 late]\n  return v0"), "operand 0 is only read, and so not written late");
    case(8, around("  asm \"\" [\"eax\" in v0, \"eax\" in v0]\n  return v0"), "the register eax is used twice");
    case(8, around("  asm \"\" [reg in v0] pure nomem\n  return v0"), "pure assembly gives a result, returns, and writes no memory");
    case(8, around("  v5 = asm \"\" [reg out i32] pure\n  return v0"), "pure assembly gives a result, returns, and writes no memory");
    case(8, around("  asm \"\" [] nomem readonly\n  return v0"), "assembly that uses no memory does not read it");
    case(8, around("  asm \"\" [] noreturn\n  return v0"), "assembly that does not return is followed by something");
    case(8, around("  v5 = asm \"\" [reg out i32] noreturn\n  unreachable"), "assembly that does not return gives nothing");
    case(8, around("  asm \"\" [@g in v0]\n  return v0"), "operand 0 is a name, and takes and gives nothing");
    let alone = "a naked function is one block of assembly that names only functions and data, and does not return";
    let naked = |body: &str| format!("lir 1\nfn @f (v0: i32) naked {{\nb0:\n{body}\n}}\n");
    assert_eq!(verify(&read(&naked("  asm \"ret\" [@f] noreturn\n  unreachable"))), []);
    case(8, naked("  return"), alone);
    case(8, naked("  asm \"\" [@f]\n  return"), alone);
    case(8, naked("  asm \"\" [reg in v0] noreturn\n  unreachable"), alone);
    case(8, naked("  pause\n  asm \"\" [] noreturn\n  unreachable"), alone);

    let with = |first: &str, may: &str, body: &str| format!("lir 1\nfn import {first}\nfn @f (v0: ptr) may [{may}] {{\nb0:\n{body}\n}}\n");
    case(10, with("@g ()", "", "  trap"), "this traps, and the function does not say that it may");
    case(10, with("@g () may [io]", "alloc", "  call @g()\n  return"), "this may do `io`, and the function does not say so");
    case(10, with("@g ()", "io, trap", "  call @g()\n  return"), "this may do `alloc`, `block`, `suspend`, and the function does not say so");
    case(10, with("@g ()", "trap", "  v1 = load i8 v0 volatile\n  return"), "this may do `io`, and the function does not say so");
    case(10, with("@g ()", "trap", "  store ptr v0, v0 volatile\n  return"), "this may do `io`, and the function does not say so");
    case(10, with("@g ()", "trap", "  asm \"nop\" []\n  return"), "this may do `io`, and the function does not say so");
    case(10, with("@g ()", "trap", "  call v0() as () may [block]\n  return"), "this may do `block`, and the function does not say so");
    let pointer = "  v1 = func @g\n  call v1(v0) as (ptr) may []\n  return";
    case(10, with("@g (ptr) may [io]", "io", pointer), "a function of these types may do `io`, and the call does not say so");
    case(9, "lir 1\nfn @f ()\n".into(), "`@f` has no body and is not imported");
    case(9, "lir 1\nfn import @f () section \"a\"\n".into(), "`@f` is imported, and its place is not decided here");
    case(9, "lir 1\nfn @f () aligned 3 {\nb0:\n  return\n}\n".into(), "the section or the alignment of `@f` is none");
    case(9, "lir 1\ndata @d align 1 section \"\" = \"\"\n".into(), "the section of `@d` has no possible name");
    case(9, "lir 1\nfn import @f () {\nb0:\n  return\n}\n".into(), "`@f` is imported and has a body");
    case(9, "lir 1\ndata @d align 3 = \"\"\n".into(), "the alignment of `@d` is no power of two");
    case(9, "lir 1\ndata @d align 8 = zero 12 with 8: @d\n".into(), "an address at 8 in `@d` is out of place");
    case(9, "lir 1\ndata @d align 8 = zero 16 with 0: @d, 4: @d\n".into(), "an address at 4 in `@d` is out of place");
    assert!(count > 80, "{count}");
}

/// What only a program can get wrong, because text cannot say it.
#[test]
fn rules_that_text_cannot_break() {
    let good = read("lir 1\nfn @f (v0: i32) -> i32 {\nb0:\n  v1 = add i32 v0, v0\n  return v1\n}\n");
    let broken = |change: fn(&mut Module)| {
        let mut m = good.clone();
        change(&mut m);
        let found = verify(&m);
        assert!(!found.is_empty());
        found.iter().map(|x| x.rule).collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>()
    };
    assert_eq!(broken(|m| m.functions[0].blocks[0].insts[0].op = Op::Binary(Binary::Add, Value(9), Value(0))), [1]);
    assert_eq!(broken(|m| m.functions[0].blocks[0].insts[0].op = Op::Func(Func(3))), [1]);
    assert_eq!(broken(|m| m.functions[0].blocks[0].insts[0].op = Op::Address(DataId(3).into())), [1]);
    assert_eq!(broken(|m| m.functions[0].blocks[0].insts[0].results[0] = Value(0)), [1, 2]);
    assert_eq!(broken(|m| m.functions[0].blocks[0].insts[0].results.clear()), [1]);
    assert_eq!(broken(|m| m.functions[0].blocks[0].insts[0].op = Op::Int(Type::I32, 1 << 32)), [3]);
    assert_eq!(broken(|m| m.functions[0].values[1] = Type::I64), [3, 5]);
    assert_eq!(broken(|m| m.functions[0].values[0] = Type::I64), [3, 4]);
    assert_eq!(broken(|m| m.functions[0].name.clear()), [9]);
    // A store says nothing about what was there before.
    let mut m = read("lir 1\nfn @f (v0: ptr, v1: i32) {\nb0:\n  store i32 v1, v0\n  return\n}\n");
    assert_eq!(verify(&m), []);
    m.functions[0].blocks[0].insts[0].op = Op::Store(Value(1), Value(0).into(), Access { written: true, ..Access::aligned(4) });
    assert_eq!(verify(&m).iter().map(|x| x.rule).collect::<Vec<_>>(), [6]);
    assert_eq!(broken(|m| m.functions.push(m.functions[0].clone())), [9]);
}

/// The text of a function after `promote`; it must be valid.
fn promoted(body: &str) -> String {
    let mut m = read(&format!("lir 1\nfn @f {body}\n"));
    assert_eq!(verify(&m), [], "before");
    promote(&mut m.functions[0]);
    let found = verify(&m);
    let text = m.to_string();
    assert_eq!(found, [], "{text}");
    assert_eq!(read(&text), m);
    text.split_once("\n\nfn @f ").expect("one function").1.trim_end().to_string()
}

/// What stands on the way to a trap is part of it, assembly that is pure has no effects, and a pointer leads
/// only to functions of its own types.
#[test]
fn effects_that_need_not_be_said() {
    for body in [
        "  call @g()\n  trap",
        "  store ptr v0, v0 volatile\n  trap",
        "  v1 = asm \"\" [reg out i32] pure nomem\n  call v0() as () may [trap]\n  return",
        "  v1 = func @g\n  call v1(v0) as (ptr) may []\n  return",
    ] {
        let m = read(&format!("lir 1\nfn import @g () may [io]\nfn @f (v0: ptr) may [trap] {{\nb0:\n{body}\n}}\n"));
        assert_eq!(verify(&m), [], "{body}");
    }
}

/// `infer` finds the least effects that fit: through chains of calls, in circles, and through pointers
/// that code or data hold.
#[test]
fn effects_are_found_out() {
    let mut m = read("lir 1
data @table align 8 = zero 16 with 0: @speak, 8: @think
fn import @write (i32) may [io]
fn import @malloc (i64) -> ptr may [alloc]
fn @speak (v0: ptr) {
b0:
  v1 = int i32 1
  call @write(v1)
  return
}
fn @think (v0: ptr) {
b0:
  return
}
fn @other (v0: i64) {
b0:
  v1 = call @malloc(v0)
  return
}
fn @chosen (v0: ptr, v1: ptr) {
b0:
  call v0(v1) as (ptr) may []
  return
}
fn @even (v0: i64) {
b0:
  call @odd(v0)
  return
}
fn @odd (v0: i64) {
b0:
  v1 = reduce i8 v0
  br v1, b1, b2
b1:
  call @even(v0)
  return
b2:
  call @other(v0)
  trap
}
fn @round (v0: i64) {
b0:
  call @round(v0)
  return
}
fn @from.c (v0: ptr) {
b0:
  call v0() as c () may [block]
  call v0() as c ()
  return
}
fn export @main () {
b0:
  v0 = addr @table
  v1 = load ptr v0
  call @chosen(v1, v0)
  return
}
");
    effects::infer(&mut m);
    assert_eq!(verify(&m), []);
    let found: Vec<String> = m.functions.iter().map(|f| format!("{} [{}]", f.name, if f.signature.may == Effects::ALL { "all".into() } else { f.signature.may.names().join(" ") })).collect();
    let expected = ["write [io]", "malloc [alloc]", "speak [io]", "think []", "other [alloc]", "chosen [io]", "even [trap]", "odd [trap]", "round []", "from.c [all]", "main [io]"];
    assert_eq!(found, expected);
    // The call says it too.
    assert!(m.to_string().contains("  call v0(v1) as (ptr) may [io]\n") && m.to_string().contains("  call v0() as c () may [block]\n"));
}

#[test]
fn slots_become_values() {
    // In a line: no parameter, and no slot.
    assert_eq!(
        promoted("(v0: i32) -> i32 {\n  slot s0 4 align 4\nb0:\n  store i32 v0, s0\n  v1 = load i32 s0\n  v2 = add i32 v1, v1\n  store i32 v2, s0\n  v3 = load i32 s0\n  return v3\n}"),
        "(v0: i32) -> i32 {\nb0:\n  v1 = add i32 v0, v0\n  return v1\n}"
    );
    // Where two ways meet, and only for what is needed there.
    assert_eq!(
        promoted("(v0: i8, v1: i32, v2: i32) -> i32 {\n  slot s0 4 align 4\n  slot s1 4 align 4\nb0:\n  br v0, b1, b2\nb1:\n  store i32 v1, s0\n  store i32 v1, s1\n  jump b3\nb2:\n  store i32 v2, s0\n  store i32 v2, s1\n  jump b3\nb3:\n  v3 = load i32 s0\n  return v3\n}"),
        "(v0: i8, v1: i32, v2: i32) -> i32 {\nb0:\n  br v0, b1, b2\nb1:\n  jump b3(v1)\nb2:\n  jump b3(v2)\nb3(v3: i32):\n  return v3\n}"
    );
    // A loop: what changes gets a parameter, and what stays the same gets none, however deep the loop.
    assert_eq!(
        promoted("(v0: i64) -> i64 {\n  slot s0 8 align 8\n  slot s1 8 align 8\nb0:\n  store i64 v0, s1\n  v1 = int i64 0\n  store i64 v1, s0\n  jump b1\nb1:\n  jump b2\nb2:\n  v2 = load i64 s0\n  v3 = load i64 s1\n  v4 = add i64 v2, v3\n  store i64 v4, s0\n  v5 = icmp.ult i64 v4, v3\n  br v5, b2, b3\nb3:\n  v6 = load i64 s0\n  v7 = icmp.eq i64 v6, v3\n  br v7, b1, b4\nb4:\n  v8 = load i64 s1\n  v9 = load i64 s0\n  v10 = add i64 v8, v9\n  return v10\n}"),
        "(v0: i64) -> i64 {\nb0:\n  v1 = int i64 0\n  jump b1(v1)\nb1(v2: i64):\n  jump b2(v2)\nb2(v3: i64):\n  v4 = add i64 v3, v0\n  v5 = icmp.ult i64 v4, v0\n  br v5, b2(v4), b3\nb3:\n  v6 = icmp.eq i64 v4, v0\n  br v6, b1(v4), b4\nb4:\n  v7 = add i64 v0, v4\n  return v7\n}"
    );
    // Parts of a slot are values of their own; a pointer and a number in the same place are one.
    assert_eq!(
        promoted("(v0: i8, v1: ptr, v2: i64, v3: f64) -> (i64, i64) {\n  slot s0 24 align 8\nb0:\n  store i8 v0, s0\n  br v0, b1, b2\nb1:\n  store ptr v1, s0+8\n  store f64 v3, s0+16\n  jump b3\nb2:\n  store i64 v2, s0+8\n  store i64 v2, s0+16\n  jump b3\nb3:\n  v4 = load i64 s0+8\n  v5 = load i64 s0+16\n  return v4, v5\n}"),
        "(v0: i8, v1: ptr, v2: i64, v3: f64) -> (i64, i64) {\nb0:\n  br v0, b1, b2\nb1:\n  v4 = bits i64 v3\n  jump b3(v1, v4)\nb2:\n  v5 = int.to.ptr ptr v2\n  jump b3(v5, v2)\nb3(v6: ptr, v7: i64):\n  v8 = ptr.to.int i64 v6\n  return v8, v7\n}"
    );
    // The blocks do not have to stand in the order in which they run.
    assert_eq!(
        promoted("(v0: i32) -> i32 {\n  slot s0 4 align 4\nb0:\n  store i32 v0, s0\n  jump b2\nb1:\n  v1 = load i32 s0\n  v2 = add i32 v1, v3\n  return v2\nb2:\n  v3 = load i32 s0\n  v4 = add i32 v3, v3\n  store i32 v4, s0\n  jump b1\n}"),
        "(v0: i32) -> i32 {\nb0:\n  v1 = add i32 v0, v0\n  v2 = add i32 v1, v0\n  return v2\n}"
    );
    // What is never stored has any value.
    assert_eq!(
        promoted("(v0: i8) -> i32 {\n  slot s0 4 align 4\nb0:\n  v1 = load i32 s0\n  return v1\n}"),
        "(v0: i8) -> i32 {\nb0:\n  v1 = int i32 0\n  return v1\n}"
    );
    // Blocks without a way to them go; so does what they do with a slot.
    assert_eq!(
        promoted("(v0: i32) -> i32 {\n  slot s0 4 align 4\nb0:\n  store i32 v0, s0\n  jump b2\nb1:\n  v1 = addr s0\n  jump b2\nb2:\n  v2 = load i32 s0\n  return v2\n}"),
        "(v0: i32) -> i32 {\nb0:\n  return v0\n}"
    );
    // Blocks that only follow one another are one, and what they hand over is known.
    assert_eq!(
        promoted("(v0: i32, v1: i8) -> i32 {\nb0:\n  jump b2(v0, v0)\nb1(v2: i32):\n  return v2\nb2(v3: i32, v4: i32):\n  v5 = add i32 v3, v4\n  jump b3(v5)\nb3(v6: i32):\n  br v1, b1(v6), b4\nb4:\n  jump b1(v3)\n}"),
        "(v0: i32, v1: i8) -> i32 {\nb0:\n  v2 = add i32 v0, v0\n  br v1, b1(v2), b2\nb1(v3: i32):\n  return v3\nb2:\n  jump b1(v0)\n}"
    );
}

#[test]
fn slots_that_stay() {
    for body in [
        // Its address gets away.
        "(v0: i32) -> ptr {\n  slot s0 4 align 4\nb0:\n  store i32 v0, s0\n  v1 = addr s0\n  return v1\n}",
        // Parts that overlap.
        "(v0: i32) -> i8 {\n  slot s0 4 align 4\nb0:\n  store i32 v0, s0\n  v1 = load i8 s0+1\n  return v1\n}",
        "(v0: i32) -> i8 {\n  slot s0 4 align 4\nb0:\n  store i32 v0, s0\n  v1 = load i8 s0\n  return v1\n}",
        // Accesses that have to happen.
        "(v0: i32) -> i32 {\n  slot s0 4 align 4\nb0:\n  store i32 v0, s0 volatile\n  v1 = load i32 s0\n  return v1\n}",
        "(v0: i32) -> i32 {\n  slot s0 4 align 4\nb0:\n  store i32 v0, s0\n  v1 = atomic.load i32 s0 relaxed\n  return v1\n}",
    ] {
        assert_eq!(promoted(body), body);
    }
    // Only the part that needs it stays, and slots are numbered again.
    assert_eq!(
        promoted("(v0: i32) -> i32 {\n  slot s0 4 align 4\n  slot s1 8 align 4\nb0:\n  store i32 v0, s0\n  store i32 v0, s1\n  store i32 v0, s1+4\n  v1 = load i8 s1+5\n  v2 = load i32 s0\n  v3 = load i32 s1\n  v4 = add i32 v2, v3\n  return v4\n}"),
        "(v0: i32) -> i32 {\n  slot s0 8 align 4\nb0:\n  store i32 v0, s0+4\n  v1 = load i8 s0+5\n  v2 = add i32 v0, v0\n  return v2\n}"
    );
}
