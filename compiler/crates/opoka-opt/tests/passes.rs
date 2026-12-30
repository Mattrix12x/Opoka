//! What each pass is good for: small functions that have to get simpler in a certain way. That they still
//! do the same is tested with random functions and with whole programs.

use opoka_lir::fold::{self, mask, signed, Bits};
use opoka_lir::*;
use opoka_opt::ranges::{bounds, bounds_of, exact_bounds, Range};
use opoka_opt::{optimise, Options};

/// Optimises a module that is given without its first line. The answer is its text.
fn better(text: &str) -> String {
    let mut m = parse(&format!("lir 1\n{text}")).unwrap_or_else(|e| panic!("{e}\n{text}"));
    if let Some(e) = verify(&m).first() {
        panic!("{e}\n{text}");
    }
    let mut o = Options { verify: true, ..Options::default() };
    optimise(&mut m, &mut o).unwrap_or_else(|e| panic!("{e}"));
    m.to_string()
}

/// Each case: what it shows, the module, what its text has to have afterwards, and what it must not have.
const CASES: &[(&str, &str, &[&str], &[&str])] = &[
    ("numbers are calculated, and rules used", "
fn export @f c (v0: i32) -> i32 {
b0:
  v1 = int i32 6
  v2 = int i32 7
  v3 = mul i32 v1, v2
  v4 = add i32 v0, v3
  v5 = sub i32 v4, v3
  v6 = int i32 8
  v7 = mul i32 v5, v6
  return v7
}", &["shl i32 v0"], &["mul", "add", "sub"]),
    ("what is known behind a branch", "
fn export @f c (v0: i64, v1: i64) -> i64 {
b0:
  v2 = icmp.ult i64 v0, v1
  br v2, b1, b2
b1:
  v3 = icmp.ugt i64 v1, v0
  v4 = icmp.eq i64 v0, v1
  br v3, b3, b2
b2:
  v5 = int i64 0
  return v5
b3:
  v6 = uext i64 v4
  v7 = int i64 9
  v8 = add i64 v6, v7
  return v8
}", &["int i64 9"], &["icmp.ugt", "icmp.eq", "add", "uext"]),
    ("the index of a loop is in range", "
fn export @f c (v0: ptr, v1: i64) -> i64 {
b0:
  v2 = int i64 0
  v3 = icmp.eq i64 v1, v2
  br v3, b4(v2), b1
b1:
  v4 = int i64 1
  v5 = sub i64 v1, v4
  jump b2(v2, v2)
b2(v6: i64, v7: i64):
  v8 = icmp.ult i64 v6, v1
  br v8, b3, b5
b3:
  v9 = offset v0, v6 * 8
  v10 = load i64 v9
  v11 = xor i64 v7, v10
  v12 = icmp.eq i64 v6, v5
  v13 = add i64 v6, v4
  br v12, b4(v11), b2(v13, v11)
b4(v14: i64):
  return v14
b5:
  trap
}", &["load i64"], &["trap", "icmp.ult"]),
    ("a counter does not overflow", "
fn export @f c (v0: i32) -> i32 {
b0:
  v1 = int i32 0
  jump b1(v1, v1)
b1(v2: i32, v3: i32):
  v4 = int i32 1000
  v5 = icmp.ult i32 v2, v4
  br v5, b2, b5
b2:
  v6 = mul i32 v2, v0
  v7 = int i32 5
  v8 = icmp.eq i32 v6, v7
  br v8, b3, b4(v3)
b3:
  v9 = int i32 1
  v10, v11 = uadd.over i32 v3, v9
  br v11, b6, b4(v10)
b4(v12: i32):
  v13 = int i32 1
  v14 = add i32 v2, v13
  jump b1(v14, v12)
b5:
  return v3
b6:
  trap
}", &["add i32"], &["trap", "uadd.over"]),
    ("a flag that one way has decided", "
fn export @f c (v0: i32, v1: i32) -> i32 {
b0:
  v2 = int i32 100
  v3 = icmp.ult i32 v0, v2
  v4 = int i8 0
  v5 = int i8 1
  v6 = int i32 0
  br v3, b1, b2(v4, v6)
b1:
  v7 = udiv i32 v2, v1
  jump b2(v5, v7)
b2(v8: i8, v9: i32):
  v10 = int i32 3
  v11 = mul i32 v9, v10
  br v8, b3, b4
b3:
  return v11
b4:
  v12 = int i32 -1
  return v12
}", &["udiv"], &["i8,", "b2(v"]),
    ("memory that has been read or written is known", "
fn export @f c (v0: ptr noalias nonnull bytes 16, v1: ptr noalias nonnull bytes 16) -> i64 {
b0:
  v2 = load i64 v0
  store i64 v2, v1
  v3 = load i64 v0
  v4 = load i64 v1
  v5 = sub i64 v3, v4
  store i64 v5, v1
  v6 = load i64 v1
  return v6
}", &["v2 = int i64 0\n  store i64 v2, v1\n  return v2"], &["load", "sub"]),
    ("loads come out of loops", "
fn export @f c (v0: ptr noalias readonly nonnull bytes 16, v1: ptr, v2: i64) -> i64 {
b0:
  v3 = int i64 0
  jump b1(v3)
b1(v4: i64):
  v5 = load i64 v0+8
  v6 = offset v1, v4 * 8
  store i64 v5, v6
  v7 = int i64 1
  v8 = add i64 v4, v7
  v9 = icmp.ult i64 v8, v2
  br v9, b1(v8), b2
b2:
  return v3
}", &["load i64 v0+8 unwritten\n  jump b1"], &[]),
    ("a call that is known, through a table", "
data @table align 8 = zero 8 with 0:@g
fn @g (v0: i64) -> i64 {
b0:
  v1 = int i64 3
  v2 = mul i64 v0, v1
  return v2
}
fn export @f c (v0: i64) -> i64 {
b0:
  v1 = load ptr @table constant
  v2 = call v1(v0) as (i64) -> i64
  return v2
}", &["mul i64 v0"], &["call", "@g", "@table"]),
    ("a constant array needs no copy", "
data @primes align 4 = \"\\x02\\x00\\x00\\x00\\x03\\x00\\x00\\x00\\x05\\x00\\x00\\x00\\x07\\x00\\x00\\x00\"
fn export @f c (v0: i64) -> i32 {
  slot s0 16 align 4
b0:
  v1 = addr s0
  v2 = addr @primes
  v3 = int i64 16
  copy v1, v2, v3 align 4
  v4 = int i64 3
  v5 = and i64 v0, v4
  v6 = offset v1, v5 * 4
  v7 = load i32 v6
  return v7
}", &["addr @primes"], &["copy", "slot"]),
    ("memory that nobody else knows", "
fn import @malloc c (i64) -> ptr may [alloc]
fn import @free c (ptr) may []
fn export @f c (v0: i64) -> i64 {
b0:
  v1 = int i64 24
  v2 = call @malloc(v1)
  v3 = int ptr 0
  v4 = icmp.eq ptr v2, v3
  br v4, b1, b2
b1:
  trap
b2:
  store i64 v0, v2+8
  v5 = load i64 v2+8
  call @free(v2)
  return v5
}", &["return v0"], &["call", "trap", "store", "load"]),
    ("a small function that calls itself", "
fn @g (v0: i64) -> i64 {
b0:
  v1 = int i64 2
  v2 = icmp.ult i64 v0, v1
  br v2, b1, b2
b1:
  return v0
b2:
  v3 = int i64 1
  v4 = sub i64 v0, v3
  v5 = call @g(v4)
  v6 = sub i64 v0, v1
  v7 = call @g(v6)
  v8 = add i64 v5, v7
  return v8
}
fn export @f c (v0: i64) -> i64 {
b0:
  v1 = call @g(v0)
  return v1
}", &["add i64 v0, v"], &[]),
    ("checks that are made once before a loop", "
fn export @f c (v0: ptr, v1: i64, v2: i64, v3: i64) -> i64 {
b0:
  v4 = int i64 0
  v5 = icmp.eq i64 v2, v4
  br v5, b5(v4), b1
b1:
  v6 = int i64 1
  v7 = sub i64 v2, v6
  jump b2(v4, v4)
b2(v8: i64, v9: i64):
  v10 = add i64 v8, v3
  v11 = icmp.ult i64 v10, v1
  br v11, b3, b6
b3:
  v12 = offset v0, v10 * 8
  v13 = load i64 v12
  v14 = xor i64 v9, v13
  v15 = icmp.eq i64 v8, v7
  br v15, b5(v14), b4
b4:
  v16 = add i64 v8, v6
  jump b2(v16, v14)
b5(v17: i64):
  return v17
b6:
  trap
}", &["and i8", "i64) cold:"], &[]),
    ("division of wide numbers that are small", "
fn export @f c (v0: i64, v1: i64) -> i64 {
b0:
  v2 = uext i128 v0
  v3 = uext i128 v1
  v4 = int i128 1
  v5 = or i128 v3, v4
  v6 = udiv i128 v2, v5
  v7 = reduce i64 v6
  return v7
}", &["udiv i64"], &["udiv i128"]),
    ("a struct is written in pieces and moved in others", "
fn export @f c (v0: ptr, v1: i32, v2: i16) {
  slot s0 16 align 8
b0:
  v3 = int i8 1
  v4 = int i32 7
  store i32 v1, s0
  store i16 v2, s0+4
  store i32 v4, s0+8
  store i8 v3, s0+12
  v5 = load i64 s0 unwritten
  v6 = load i64 s0+8 unwritten
  store i64 v5, v0
  store i64 v6, v0+8
  return
}", &["int i64 4294967303", "uext i64 v1", "uext i64 v2", "shl i64", "or i64"], &["slot", "load"]),
    ("bytes that a call can change are read again", "
fn import @g c (ptr)

fn export @f c () -> i64 {
  slot s0 8 align 8
b0:
  v0 = int i32 1
  v1 = int i32 2
  v2 = addr s0
  store i32 v0, s0
  store i32 v1, s0+4
  v3 = load i64 s0
  call @g(v2)
  v4 = load i64 s0
  v5 = xor i64 v3, v4
  return v5
}", &["int i64 8589934593", "load i64 s0"], &[]),
];

#[test]
fn passes_do_their_work() {
    for (what, text, has, has_not) in CASES {
        let now = better(text);
        for x in *has {
            assert!(now.contains(x), "{what}: there is no `{x}` in\n{now}");
        }
        for x in *has_not {
            assert!(!now.contains(x), "{what}: there is still `{x}` in\n{now}");
        }
    }
}

/// Numbers from one to another, as the analysis describes them.
fn range(ty: Type, lo: i128, hi: i128) -> Range {
    if lo >= 0 { Range::unsigned(ty, lo as Bits, hi as Bits) } else { Range::signed(ty, lo, hi) }
}

/// For all operations on 8 bits: whatever the operands are inside of their bounds, the result is inside of
/// its own.
#[test]
fn bounds_hold() {
    let ty = Type::I8;
    let ends: [i128; 10] = [-128, -100, -17, -1, 0, 1, 16, 100, 127, 200];
    let ranges: Vec<Range> = ends.iter().flat_map(|a| ends.iter().map(move |b| (*a, *b))).filter(|(a, b)| a <= b && (*a >= 0 || *b <= 127) && *b <= 255).map(|(a, b)| range(ty, a, b)).collect();
    let within = |r: &Range, v: Bits| r.ulo <= v && v <= r.uhi && r.slo <= signed(ty, v) && signed(ty, v) <= r.shi;
    let numbers = |r: &Range| (0..256).filter(|v| within(r, *v)).collect::<Vec<Bits>>();
    let (x, y) = (Value(0), Value(1));
    let mut count = 0;
    for a in &ranges {
        assert!(!numbers(a).is_empty());
        for u in [Unary::Neg, Unary::Not, Unary::CountOnes, Unary::LeadingZeros, Unary::TrailingZeros, Unary::ReverseBits] {
            let r = bounds_of(&Op::Unary(u, x), ty, |_| *a, |_| ty);
            for v in numbers(a) {
                let n = fold::unary(u, ty, v).expect("defined");
                assert!(within(&r, n), "{} {v} = {n}, and {a:?} gives {r:?}", u.name());
            }
        }
        for b in &ranges {
            for &o in Binary::ALL.iter().filter(|o| !o.name().starts_with('f') && **o != Binary::CopySign) {
                let r = bounds_of(&Op::Binary(o, x, y), ty, |v| if v == x { *a } else { *b }, |_| ty);
                for v in numbers(a) {
                    for w in numbers(b).into_iter().step_by(5) {
                        if let Some(n) = fold::binary(o, ty, v, w) {
                            assert!(within(&r, n), "{} {v}, {w} = {n}, and {a:?}, {b:?} give {r:?}", o.name());
                            count += 1;
                        }
                    }
                }
            }
            for &o in Overflowing::ALL {
                for fits in [false, true] {
                    let Some(r) = exact_bounds(o, *a, *b, ty, fits) else { continue };
                    for v in numbers(a) {
                        for w in numbers(b).into_iter().step_by(5) {
                            let (n, over) = fold::overflowing(o, ty, v, w);
                            assert!(fits || !over, "{} {v}, {w} overflows, and {a:?}, {b:?} say that it never does", o.name());
                            assert!(over || within(&r, n), "{} {v}, {w} = {n}, and {a:?}, {b:?} give {r:?}", o.name());
                        }
                    }
                }
            }
        }
    }
    println!("{count} results");
    assert_eq!(mask(ty), 255);
}

/// Writes down what is said about many bounds of all widths, for `tests/proofs/ranges.py`, which proves the
/// same formulas for all bounds. Without `RANGES=file` nothing is written, but no answer may be empty.
#[test]
fn bounds_on_record() {
    let mut seed = 7u64;
    let mut next = || {
        seed = seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
        seed >> 20
    };
    let mut out = String::new();
    let (x, y) = (Value(0), Value(1));
    for i in 0..30_000 {
        let ty = [Type::I8, Type::I16, Type::I32, Type::I64, Type::I128][i % 5];
        let mut number = || match next() % 6 {
            0 => next() as Bits % 5,
            1 => mask(ty) - next() as Bits % 5,
            2 => (mask(ty) >> 1).wrapping_add(next() as Bits % 5).wrapping_sub(2),
            3 => next() as Bits % 200,
            _ => (next() as Bits) << 84 ^ (next() as Bits) << 42 ^ next() as Bits,
        } & mask(ty);
        // The bounds around three numbers, and those of one of them.
        let mut some = || {
            let n = [number(), number(), number()];
            let one = |n: Bits| Range::one(ty, n);
            let around = |a: Range, b: Range| Range { ulo: a.ulo.min(b.ulo), uhi: a.uhi.max(b.uhi), slo: a.slo.min(b.slo), shi: a.shi.max(b.shi) };
            match n[0] % 4 {
                0 => one(n[0]),
                1 => around(one(n[0]), one(n[1])),
                _ => around(around(one(n[0]), one(n[1])), one(n[2])),
            }
        };
        let (a, b) = (some(), some());
        let show = |r: &Range| format!("{} {} {} {}", r.ulo, r.uhi, r.slo, r.shi);
        let mut say = |what: String, ty: Type, r: Option<Range>| {
            assert!(r.is_none_or(|r| r.ulo <= r.uhi && r.slo <= r.shi), "{what} {a:?} {b:?}: {r:?}");
            out += &format!("{what} {} {} {} {}\n", ty.bits(), show(&a), show(&b), r.map_or("- - - -".into(), |r| show(&r)));
        };
        let of = |v: Value| if v == x { a } else { b };
        match i / 5 % 4 {
            0 => {
                for u in [Unary::Neg, Unary::Not] {
                    say(u.name().into(), ty, Some(bounds_of(&Op::Unary(u, x), ty, of, |_| ty)));
                }
                for p in Compare::ALL {
                    let r = bounds(*p, a, ty);
                    // Nothing is less than the least number.
                    if r.ulo <= r.uhi && r.slo <= r.shi {
                        say(format!("is.{}", p.name()), ty, Some(r));
                    }
                }
                for to in [Type::I8, Type::I16, Type::I32, Type::I64].into_iter().filter(|t| t.bits() < ty.bits()) {
                    say("reduce".into(), to, Some(bounds_of(&Op::Convert(Convert::Reduce, x, to), to, of, |_| ty)));
                }
            }
            1 => for &o in Overflowing::ALL {
                for fits in [false, true] {
                    // What is known to fit does for some of the numbers.
                    if let r = exact_bounds(o, a, b, ty, fits) && r.is_none_or(|r| r.ulo <= r.uhi && r.slo <= r.shi) {
                        say(format!("{}{}", o.name(), if fits { ".fits" } else { "" }), ty, r);
                    }
                }
            }
            _ => for &o in Binary::ALL.iter().filter(|o| !o.name().starts_with('f') && **o != Binary::CopySign) {
                say(o.name().into(), ty, Some(bounds_of(&Op::Binary(o, x, y), ty, of, |_| ty)));
            }
        }
    }
    if let Some(file) = std::env::var_os("RANGES") {
        std::fs::write(file, out).expect("the file can be written");
    }
}

/// A product with a constant fits exactly for the numbers that are said.
#[test]
fn products_that_fit() {
    for n in (-128i128..=127).filter(|n| *n != 0) {
        let (from, to) = opoka_opt::simplify::fits_times(n, Type::I8);
        for x in -128i128..=127 {
            assert_eq!((from..=to).contains(&x), (-128..=127).contains(&(x * n)), "{x} * {n}");
        }
    }
}

/// Each copy of such a function brings five new calls, from places that are the same each time.
#[test]
fn copies_of_a_function_that_calls_itself_have_an_end() {
    let calls: String = (0..5).map(|i| format!("  v{} = call @g(v{}) !2:{i}\n  v{} = mul i32 v{0}, v0\n  v{} = xor i32 v{2}, v3\n", 3 * i + 10, if i == 0 { 3 } else { 3 * i + 9 }, 3 * i + 11, 3 * i + 12)).collect();
    let after = better(&format!("target \"x86_64-linux\"\nfile \"a\"\n\nfn export @f \"f\" in 0:9 (v0: i32) -> i32 {{\nb0:\n  v1 = call @g(v0) !9:1\n  return v1\n}}\n\nfn @g \"g\" in 0:1 (v0: i32) -> i32 {{\nb0:\n  v1 = int i32 0\n  v2 = icmp.slt i32 v0, v1\n  br v2, b1, b2\nb1:\n  return v1\nb2:\n  v9 = int i32 1\n  v3 = sub i32 v0, v9\n{calls}  return v24\n}}\n"));
    assert!(after.lines().count() < 2000, "{} lines", after.lines().count());
}
