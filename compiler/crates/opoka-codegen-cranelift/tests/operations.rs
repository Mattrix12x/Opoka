//! Each operation of LIR does what `docs/IR.md` says. For each one and each type that it takes, a
//! function applies it to a table of inputs and compares with what Rust calculates. The tables hold the
//! numbers at the edges of each type, and random ones. The interpreter for LIR runs the same module, so
//! it and machine code mean the same.

use opoka_link::{runner, Tools};
use opoka_lir::{Lane, Type};
use opoka_target::{System, Target, TARGETS};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;

/// Values as bits, one or more for each lane of a vector.
type Bits = u128;

/// An operation on up to three inputs.
struct Case {
    name: String,
    inputs: [Type; 3],
    output: Type,
    /// The instructions: `{a}`, `{b}` and `{c}` are the inputs and `{r}` the result.
    text: String,
    rows: Vec<[Bits; 3]>,
    expected: Vec<Bits>,
}

const INTS: [Type; 5] = [Type::I8, Type::I16, Type::I32, Type::I64, Type::I128];
const FLOATS: [Type; 2] = [Type::F32, Type::F64];
const VECTORS: [Type; 6] = [
    Type::Vector(Lane::I8, 16),
    Type::Vector(Lane::I16, 8),
    Type::Vector(Lane::I32, 4),
    Type::Vector(Lane::I64, 2),
    Type::Vector(Lane::F32, 4),
    Type::Vector(Lane::F64, 2),
];

fn mask(v: u128, bits: u32) -> u128 {
    if bits >= 128 { v } else { v & ((1 << bits) - 1) }
}
/// With its sign.
fn s(v: u128, bits: u32) -> i128 {
    if bits >= 128 { v as i128 } else { ((v << (128 - bits)) as i128) >> (128 - bits) }
}

/// The same pseudo-random numbers in every run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn wide(&mut self) -> u128 {
        (self.next() as u128) << 64 | self.next() as u128
    }
}

fn samples(t: Type, r: &mut Random) -> Vec<Bits> {
    let n = t.bits();
    let mut out: Vec<Bits> = match t {
        Type::F32 => [0.0, -0.0, 1.0, -1.0, 0.5, -0.5, 1.5, 2.5, -2.5, 0.1, 1e10, -1e10, 3.7, -3.7, 127.5, -128.9, -129.0, 255.5, 256.0, f32::MAX, f32::MIN, f32::MIN_POSITIVE, 1e-45, f32::INFINITY, f32::NEG_INFINITY, f32::NAN, 2147483648.0, 4294967296.0, 9.223372e18, 1.8446744e19, 1.7014118e38, 8388609.0]
            .iter().map(|v: &f32| v.to_bits() as Bits).collect(),
        Type::F64 => [0.0, -0.0, 1.0, -1.0, 0.5, -0.5, 1.5, 2.5, -2.5, 0.1, 1e10, -1e10, 3.7, -3.7, 127.5, -128.9, -129.0, 255.5, 256.0, f64::MAX, f64::MIN, f64::MIN_POSITIVE, 5e-324, f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 2147483647.0, 2147483648.0, 4294967296.0, 9223372036854775808.0, 18446744073709551616.0, 1.7014118346046923e38, 3.402823669209385e38, 4503599627370497.5]
            .iter().map(|v: &f64| v.to_bits() as Bits).collect(),
        Type::Vector(l, count) => {
            // Lanes from the samples of their type, in many combinations.
            let lanes = samples(l.of(), r);
            return (0..lanes.len()).map(|i| (0..count as usize).fold(0, |v, k| v | lanes[(i + k * 7) % lanes.len()] << (k as u32 * l.of().bits()))).collect();
        }
        _ => {
            let top = 1u128 << (n - 1);
            [0, 1, 2, 3, 5, 7, 10, 100, u128::MAX / 3, u128::MAX / 3 * 2, top - 1, top - 2, top, top + 1, u128::MAX, u128::MAX - 1, u128::MAX - 6, 1 << (n / 2)].to_vec()
        }
    };
    for _ in 0..6 {
        out.push(match t {
            Type::F32 => (((r.next() as i32) as f32) / 1000.0).to_bits() as Bits,
            Type::F64 => ((r.next() as i64 as f64) / 1e12).to_bits() as Bits,
            _ => r.wide(),
        });
    }
    out.into_iter().map(|v| mask(v, n)).collect()
}

/// Applies a function of scalars to each lane.
fn by_lane(t: Type, to: u32, f: impl Fn(Bits, Bits) -> Bits, a: Bits, b: Bits) -> Bits {
    let Type::Vector(l, n) = t else { return f(a, b) };
    let size = l.of().bits();
    (0..n as u32).fold(0, |v, k| v | mask(f(mask(a >> (k * size), size), mask(b >> (k * size), size)), to) << (k * to))
}

struct Cases {
    list: Vec<Case>,
    random: Random,
}

impl Cases {
    fn add(&mut self, name: String, inputs: [Type; 3], output: Type, text: &str, rows: Vec<[Bits; 3]>, f: impl Fn(Bits, Bits, Bits) -> Bits) {
        let expected = rows.iter().map(|r| mask(f(r[0], r[1], r[2]), output.bits())).collect();
        self.list.push(Case { name, inputs, output, text: text.into(), rows, expected });
    }
    fn unary(&mut self, op: &str, t: Type, output: Type, f: impl Fn(Bits) -> Bits) {
        let rows = samples(t, &mut self.random).into_iter().map(|a| [a, 0, 0]).collect();
        let shown = if op.contains(' ') { format!("{{r}} = {op} {{a}}") } else { format!("{{r}} = {op} {t} {{a}}") };
        self.add(format!("{op} {t}"), [t, Type::I8, Type::I8], output, &shown, rows, |a, _, _| f(a));
    }
    fn binary_of(&mut self, name: &str, text: &str, t: Type, output: Type, fits: impl Fn(Bits, Bits) -> bool, f: impl Fn(Bits, Bits) -> Bits) {
        let (x, y) = (samples(t, &mut self.random), samples(t, &mut self.random));
        let rows: Vec<[Bits; 3]> = x.iter().flat_map(|a| y.iter().map(move |b| [*a, *b, 0])).filter(|r| fits(r[0], r[1])).collect();
        assert!(rows.len() > 30);
        self.add(format!("{name} {t}"), [t, t, Type::I8], output, text, rows, |a, b, _| f(a, b));
    }
    fn binary(&mut self, op: &str, t: Type, output: Type, f: impl Fn(Bits, Bits) -> Bits) {
        self.binary_of(op, &format!("{{r}} = {op} {t} {{a}}, {{b}}"), t, output, |_, _| true, f);
    }
}

fn f(v: Bits, t: Type) -> f64 {
    if t.lane() == Type::F32 { f32::from_bits(v as u32) as f64 } else { f64::from_bits(v as u64) }
}
/// A float operation in its own precision.
fn of(t: Type, a: Bits, b: Bits, single: fn(f32, f32) -> f32, double: fn(f64, f64) -> f64) -> Bits {
    if t.lane() == Type::F32 { single(f32::from_bits(a as u32), f32::from_bits(b as u32)).to_bits() as Bits } else { double(f64::from_bits(a as u64), f64::from_bits(b as u64)).to_bits() as Bits }
}

fn cases() -> Vec<Case> {
    let mut c = Cases { list: Vec::new(), random: Random(0x9e3779b97f4a7c15) };
    for t in INTS {
        let n = t.bits();
        c.unary("popcnt", t, t, |a| a.count_ones() as Bits);
        c.unary("clz", t, t, |a| (a.leading_zeros() - (128 - n)) as Bits);
        c.unary("ctz", t, t, |a| a.trailing_zeros().min(n) as Bits);
        c.unary("bswap", t, t, |a| a.swap_bytes() >> (128 - n));
        c.unary("bitrev", t, t, |a| a.reverse_bits() >> (128 - n));
        let fine = |a: Bits, b: Bits| b != 0 && !(s(b, n) == -1 && s(a, n) == i128::MIN >> (128 - n));
        c.binary_of("sdiv", &format!("{{r}} = sdiv {t} {{a}}, {{b}}"), t, t, fine, |a, b| (s(a, n) / s(b, n)) as Bits);
        c.binary_of("srem", &format!("{{r}} = srem {t} {{a}}, {{b}}"), t, t, fine, |a, b| (s(a, n) % s(b, n)) as Bits);
        c.binary_of("udiv", &format!("{{r}} = udiv {t} {{a}}, {{b}}"), t, t, |_, b| b != 0, |a, b| a / b);
        c.binary_of("urem", &format!("{{r}} = urem {t} {{a}}, {{b}}"), t, t, |_, b| b != 0, |a, b| a % b);
        c.binary("shl", t, t, |a, b| a << (b % n as u128));
        c.binary("lshr", t, t, |a, b| a >> (b % n as u128));
        c.binary("ashr", t, t, |a, b| (s(a, n) >> (b % n as u128)) as Bits);
        type Exact = fn(Bits, Bits, u32) -> (Bits, bool);
        let over: [(&str, Exact); 6] = [
            ("sadd.over", |a, b, n| { let (v, o) = s(a, n).overflowing_add(s(b, n)); (v as Bits, o || s(v as Bits, n) != v) }),
            ("uadd.over", |a, b, n| { let (v, o) = a.overflowing_add(b); (v, o || mask(v, n) != v) }),
            ("ssub.over", |a, b, n| { let (v, o) = s(a, n).overflowing_sub(s(b, n)); (v as Bits, o || s(v as Bits, n) != v) }),
            ("usub.over", |a, b, _| (a.wrapping_sub(b), a < b)),
            ("smul.over", |a, b, n| { let (v, o) = s(a, n).overflowing_mul(s(b, n)); (v as Bits, o || s(v as Bits, n) != v) }),
            ("umul.over", |a, b, n| { let (v, o) = a.overflowing_mul(b); (v, o || mask(v, n) != v) }),
        ];
        for (op, exact) in over {
            c.binary_of(op, &format!("{{r}}, v90 = {op} {t} {{a}}, {{b}}"), t, t, |_, _| true, |a, b| exact(a, b, n).0);
            c.binary_of(&format!("{op}, the second result,"), &format!("v90, {{r}} = {op} {t} {{a}}, {{b}}"), t, Type::I8, |_, _| true, |a, b| exact(a, b, n).1 as Bits);
        }
        // Between the integer types.
        for to in INTS {
            if to.size() < t.size() {
                c.unary(&format!("reduce {to}"), t, to, |a| a);
            } else if to.size() > t.size() {
                c.unary(&format!("sext {to}"), t, to, |a| s(a, n) as Bits);
                c.unary(&format!("uext {to}"), t, to, |a| a);
            }
        }
        c.unary("sint.to.float f32", t, Type::F32, |a| (s(a, n) as f32).to_bits() as Bits);
        c.unary("sint.to.float f64", t, Type::F64, |a| (s(a, n) as f64).to_bits() as Bits);
        c.unary("uint.to.float f32", t, Type::F32, |a| (a as f32).to_bits() as Bits);
        c.unary("uint.to.float f64", t, Type::F64, |a| (a as f64).to_bits() as Bits);
        for from in FLOATS {
            c.unary(&format!("float.to.sint {t}"), from, t, |a| {
                let (v, most) = (f(a, from), i128::MAX >> (128 - n));
                (v as i128).clamp(-most - 1, most) as Bits
            });
            c.unary(&format!("float.to.uint {t}"), from, t, |a| (f(a, from) as u128).min(u128::MAX >> (128 - n)));
        }
    }
    // Operations that take integers and vectors of them.
    for t in INTS.into_iter().chain(VECTORS.into_iter().filter(|v| v.lane().is_int())) {
        let n = t.lane().bits();
        c.unary("neg", t, t, |a| by_lane(t, n, |a, _| a.wrapping_neg(), a, 0));
        c.unary("not", t, t, |a| !a);
        type Op = fn(Bits, Bits, u32) -> Bits;
        let ops: [(&str, Op); 10] = [
            ("add", |a, b, _| a.wrapping_add(b)),
            ("sub", |a, b, _| a.wrapping_sub(b)),
            ("mul", |a, b, _| a.wrapping_mul(b)),
            ("and", |a, b, _| a & b),
            ("or", |a, b, _| a | b),
            ("xor", |a, b, _| a ^ b),
            ("smin", |a, b, n| s(a, n).min(s(b, n)) as Bits),
            ("umin", |a, b, _| a.min(b)),
            ("smax", |a, b, n| s(a, n).max(s(b, n)) as Bits),
            ("umax", |a, b, _| a.max(b)),
        ];
        for (op, calculate) in ops {
            c.binary(op, t, t, |a, b| by_lane(t, n, |a, b| calculate(a, b, n), a, b));
        }
        type Test = fn(Bits, Bits, u32) -> bool;
        let tests: [(&str, Test); 10] = [
            ("eq", |a, b, _| a == b),
            ("ne", |a, b, _| a != b),
            ("slt", |a, b, n| s(a, n) < s(b, n)),
            ("sle", |a, b, n| s(a, n) <= s(b, n)),
            ("sgt", |a, b, n| s(a, n) > s(b, n)),
            ("sge", |a, b, n| s(a, n) >= s(b, n)),
            ("ult", |a, b, _| a < b),
            ("ule", |a, b, _| a <= b),
            ("ugt", |a, b, _| a > b),
            ("uge", |a, b, _| a >= b),
        ];
        for (op, holds) in tests {
            match t {
                Type::Vector(..) => c.binary(&format!("icmp.{op}"), t, t, |a, b| by_lane(t, n, |a, b| if holds(a, b, n) { u128::MAX } else { 0 }, a, b)),
                _ => c.binary(&format!("icmp.{op}"), t, Type::I8, |a, b| holds(a, b, n) as Bits),
            }
        }
    }
    for t in FLOATS.into_iter().chain(VECTORS.into_iter().filter(|v| v.lane().is_float())) {
        let n = t.lane().bits();
        type One = (&'static str, fn(f32, f32) -> f32, fn(f64, f64) -> f64);
        let ops: [One; 7] = [
            ("fneg", |a, _| -a, |a, _| -a),
            ("fabs", |a, _| a.abs(), |a, _| a.abs()),
            ("sqrt", |a, _| a.sqrt(), |a, _| a.sqrt()),
            ("floor", |a, _| a.floor(), |a, _| a.floor()),
            ("ceil", |a, _| a.ceil(), |a, _| a.ceil()),
            ("ftrunc", |a, _| a.trunc(), |a, _| a.trunc()),
            ("nearest", |a, _| a.round_ties_even(), |a, _| a.round_ties_even()),
        ];
        for (op, single, double) in ops {
            c.unary(op, t, t, |a| by_lane(t, n, |a, _| of(t, a, a, single, double), a, 0));
        }
        let ops: [One; 4] = [
            ("fadd", |a, b| a + b, |a, b| a + b),
            ("fsub", |a, b| a - b, |a, b| a - b),
            ("fmul", |a, b| a * b, |a, b| a * b),
            ("fdiv", |a, b| a / b, |a, b| a / b),
        ];
        for (op, single, double) in ops {
            c.binary(op, t, t, |a, b| by_lane(t, n, |a, b| of(t, a, b, single, double), a, b));
        }
        if t.is_float() {
            c.binary("frem", t, t, |a, b| of(t, a, b, |a, b| a % b, |a, b| a % b));
            c.binary("copysign", t, t, |a, b| of(t, a, b, |a, b| a.copysign(b), |a, b| a.copysign(b)));
        }
        type Test = fn(f64, f64) -> bool;
        let tests: [(&str, Test); 6] = [("eq", |a, b| a == b), ("ne", |a, b| a != b), ("lt", |a, b| a < b), ("le", |a, b| a <= b), ("gt", |a, b| a > b), ("ge", |a, b| a >= b)];
        for (op, holds) in tests {
            let to = match t {
                Type::Vector(Lane::F32, n) => Type::Vector(Lane::I32, n),
                Type::Vector(_, n) => Type::Vector(Lane::I64, n),
                _ => Type::I8,
            };
            let yes = if to == Type::I8 { 1 } else { u128::MAX };
            c.binary(&format!("fcmp.{op}"), t, to, |a, b| by_lane(t, n, |a, b| if holds(f(a, t), f(b, t)) { yes } else { 0 }, a, b));
        }
    }
    c.unary("fpromote f64", Type::F32, Type::F64, |a| (f32::from_bits(a as u32) as f64).to_bits() as Bits);
    c.unary("fdemote f32", Type::F64, Type::F32, |a| (f64::from_bits(a as u64) as f32).to_bits() as Bits);
    c.unary("bits i32", Type::F32, Type::I32, |a| a);
    c.unary("bits f64", Type::I64, Type::F64, |a| a);
    c.unary("bits i128", VECTORS[1], Type::I128, |a| a);
    c.unary("bits f32x4", Type::I128, VECTORS[4], |a| a);

    // What chooses.
    for t in INTS.into_iter().chain(FLOATS).chain([Type::Ptr(0)]).chain(VECTORS) {
        let (x, y) = (samples(if t.is_ptr() { Type::I64 } else { t }, &mut c.random), samples(if t.is_ptr() { Type::I64 } else { t }, &mut c.random));
        let rows = x.iter().zip(y).flat_map(|(a, b)| [0, 1, 2, 128, 255].map(|w| [w, *a, b])).collect();
        c.add(format!("select {t}"), [Type::I8, t, t], t, &format!("{{r}} = select {t} {{a}}, {{b}}, {{c}}"), rows, |w, a, b| if w != 0 { a } else { b });
    }
    // Addresses are numbers.
    let rows: Vec<[Bits; 3]> = [0u64, 8, 1 << 40].iter().flat_map(|a| [0i64, 1, 5, -1, -1000].map(|b| [*a as Bits, b as u64 as Bits, 0])).collect();
    for stride in [0u32, 1, 3, 8, 24, 4096] {
        c.add(format!("offset * {stride}"), [Type::Ptr(0), Type::I64, Type::I8], Type::Ptr(0), &format!("{{r}} = offset {{a}}, {{b}} * {stride}"), rows.clone(), move |a, b, _| (a as u64).wrapping_add((b as u64).wrapping_mul(stride as u64)) as Bits);
    }
    c.add("ptr.to.int and back".into(), [Type::Ptr(0), Type::I8, Type::I8], Type::Ptr(0), "v90 = addr {a}+16\n  v91 = ptr.to.int i64 v90\n  v92 = int i64 -16\n  v93 = add i64 v91, v92\n  {r} = int.to.ptr ptr v93", rows, |a, _, _| a);

    memory(&mut c);
    vectors(&mut c);
    c.list
}

/// Loads, stores and atomic operations, each on a slot.
fn memory(c: &mut Cases) {
    for t in INTS.into_iter().chain(FLOATS).chain(VECTORS) {
        for (how, aligned) in [("", 0), (" align 1", 1), (" volatile", 0), (" align 1 volatile", 1)] {
            let text = format!("store {t} {{a}}, s0+{aligned}{how}\n  {{r}} = load {t} s0+{aligned}{how}");
            let rows = samples(t, &mut c.random).into_iter().map(|a| [a, 0, 0]).collect();
            c.add(format!("store and load {t}{how}"), [t, Type::I8, Type::I8], t, &text, rows, |a, _, _| a);
        }
    }
    for t in [Type::I8, Type::I16, Type::I32, Type::I64] {
        let n = t.bits();
        for order in ["relaxed", "acquire", "release", "acq_rel", "seq_cst"] {
            let (load, store) = (if matches!(order, "release" | "acq_rel") { "acquire" } else { order }, if matches!(order, "acquire" | "acq_rel") { "release" } else { order });
            let text = format!("atomic.store {t} {{a}}, s0+8 {store}\n  pause\n  fence seq_cst\n  fence acquire signal\n  {{r}} = atomic.load {t} s0+8 {load}");
            let rows = samples(t, &mut c.random).into_iter().map(|a| [a, 0, 0]).collect();
            c.add(format!("atomic.store and atomic.load {t} {order}"), [t, Type::I8, Type::I8], t, &text, rows, |a, _, _| a);
        }
        type Op = fn(Bits, Bits, u32) -> Bits;
        let ops: [(&str, Op); 10] = [
            ("swap", |_, b, _| b),
            ("add", |a, b, _| a.wrapping_add(b)),
            ("sub", |a, b, _| a.wrapping_sub(b)),
            ("and", |a, b, _| a & b),
            ("or", |a, b, _| a | b),
            ("xor", |a, b, _| a ^ b),
            ("smin", |a, b, n| s(a, n).min(s(b, n)) as Bits),
            ("umin", |a, b, _| a.min(b)),
            ("smax", |a, b, n| s(a, n).max(s(b, n)) as Bits),
            ("umax", |a, b, _| a.max(b)),
        ];
        for (op, new) in ops {
            let text = format!("store {t} {{a}}, s0+8\n  {{r}} = atomic.{op} {t} s0+8, {{b}} seq_cst");
            c.binary_of(&format!("atomic.{op}, the value before,"), &text, t, t, |_, _| true, |a, _| a);
            let text = format!("store {t} {{a}}, s0+8\n  v90 = atomic.{op} {t} s0+8, {{b}} relaxed\n  {{r}} = load {t} s0+8");
            c.binary_of(&format!("atomic.{op}, the value after,"), &text, t, t, |_, _| true, |a, b| new(a, b, n));
        }
        let some = samples(t, &mut c.random);
        let rows: Vec<[Bits; 3]> = some.iter().flat_map(|a| [[*a, *a, some[3]], [*a, some[4], some[5]], [*a, mask(a ^ 1, n), 0]]).collect();
        let text = format!("store {t} {{a}}, s0+8\n  {{r}} = atomic.cas {t} s0+8, {{b}}, {{c}} acq_rel, relaxed");
        c.add(format!("atomic.cas {t}, the value before"), [t; 3], t, &text, rows.clone(), |a, _, _| a);
        let text = format!("store {t} {{a}}, s0+8\n  v90 = atomic.cas {t} s0+8, {{b}}, {{c}} seq_cst, seq_cst\n  {{r}} = load {t} s0+8");
        c.add(format!("atomic.cas {t}, the value after"), [t; 3], t, &text, rows, |a, b, x| if a == b { x } else { a });
    }
    let bytes: Vec<[Bits; 3]> = (0..=255).step_by(17).map(|b| [b, 0, 0]).collect();
    let text = "v90 = addr s1\n  v91 = int i8 0\n  v92 = int i64 200\n  fill v90, v91, v92 align 1\n  v93 = addr s1+3\n  v94 = int i64 100\n  fill v93, {a}, v94 align 1\n  {r} = load i128 s1+90 align 1";
    c.add("fill".into(), [Type::I8; 3], Type::I128, text, bytes, |b, _, _| (0..13).fold(0, |v, k| v | b << (8 * k)));
    let rows: Vec<[Bits; 3]> = samples(Type::I128, &mut c.random).into_iter().map(|a| [a, 0, 0]).collect();
    // The second copy moves bytes onto themselves, four places further.
    let text = |overlap: &str| format!("store i128 {{a}}, s1+16\n  v90 = addr s1+16\n  v91 = addr s1+100\n  v92 = int i64 16\n  copy v91, v90, v92 align 1{overlap}\n  {{r}} = load i128 s1+100 align 1");
    c.add("copy".into(), [Type::I128, Type::I8, Type::I8], Type::I128, &text(""), rows.clone(), |a, _, _| a);
    c.add("copy overlap".into(), [Type::I128, Type::I8, Type::I8], Type::I128, &text(" overlap").replace("s1+100", "s1+20"), rows, |a, _, _| a);
    // A slot that is aligned more than the stack is.
    let rows = vec![[0; 3]];
    c.add("a slot that is aligned to 256".into(), [Type::I64; 3], Type::I64, "v90 = addr s2\n  v91 = ptr.to.int i64 v90\n  v92 = int i64 255\n  {r} = and i64 v91, v92", rows, |_, _, _| 0);
}

fn vectors(c: &mut Cases) {
    for t in VECTORS {
        let Type::Vector(l, count) = t else { unreachable!() };
        let (lane, n) = (l.of(), l.of().bits());
        c.unary(&format!("splat {t}"), lane, t, |a| (0..count as u32).fold(0, |v, k| v | a << (k * n)));
        for k in [0, 1, count - 1] {
            let rows: Vec<[Bits; 3]> = samples(t, &mut c.random).into_iter().zip(samples(lane, &mut c.random)).map(|(a, b)| [a, b, 0]).collect();
            c.add(format!("lane {k} of {t}"), [t, lane, Type::I8], lane, &format!("{{r}} = lane {{a}}, {k}"), rows.clone(), move |a, _, _| mask(a >> (k as u32 * n), n));
            c.add(format!("with.lane {k} of {t}"), [t, lane, Type::I8], t, &format!("{{r}} = with.lane {{a}}, {k}, {{b}}"), rows, move |a, b, _| a & !(mask(u128::MAX, n) << (k as u32 * n)) | b << (k as u32 * n));
        }
        // Lanes of both vectors, in no order, one of them twice.
        let lanes: Vec<u8> = (0..count).map(|k| (k * 5 + 3) % (2 * count)).collect();
        let shown = lanes.iter().map(|l| l.to_string()).collect::<Vec<_>>().join(", ");
        c.binary_of(&format!("shuffle [{shown}]"), &format!("{{r}} = shuffle {{a}}, {{b}} [{shown}]"), t, t, |_, _| true, |a, b| {
            lanes.iter().enumerate().fold(0, |v, (i, l)| {
                let from = if *l < count { a >> (*l as u32 * n) } else { b >> ((*l - count) as u32 * n) };
                v | mask(from, n) << (i as u32 * n)
            })
        });
    }
}

/// A module whose `main` applies each case to its table, and writes for each the number of the first
/// row whose result is wrong, or -1.
fn module(cases: &[Case]) -> String {
    let mut out = String::from("lir 1\n");
    let mut tables: BTreeMap<Vec<u8>, String> = BTreeMap::new();
    let mut table = |out: &mut String, values: Vec<Bits>| {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let next = format!("table{}", tables.len());
        tables.entry(bytes).or_insert_with_key(|bytes| {
            let text: String = bytes.iter().map(|b| format!("\\x{b:02x}")).collect();
            let _ = writeln!(out, "data @{next} align 16 = \"{text}\"");
            next
        }).clone()
    };
    let _ = writeln!(out, "data @results write align 8 = zero {}", 8 * cases.len());
    let mut main = String::new();
    for (k, c) in cases.iter().enumerate() {
        let (rows, expected) = (table(&mut out, c.rows.iter().flatten().copied().collect()), table(&mut out, c.expected.clone()));
        let [x, y, z] = c.inputs;
        let text = c.text.replace("{a}", "v10").replace("{b}", "v11").replace("{c}", "v12").replace("{r}", "v20");
        let t = c.output;
        // The same bits; any NaN is as good as another.
        let same = match t {
            Type::Vector(l, _) if l.of().is_float() => {
                let to = Type::Vector(if l.of() == Type::F32 { Lane::I32 } else { Lane::I64 }, (128 / l.of().bits()) as u8);
                format!("v30 = bits {to} v20\n  v31 = bits {to} v21\n  v32 = icmp.eq {to} v30, v31\n  v33 = fcmp.ne {t} v20, v20\n  v34 = fcmp.ne {t} v21, v21\n  v35 = and {to} v33, v34\n  v36 = or {to} v32, v35\n  v37 = bits i128 v36\n  v38 = int i128 -1\n  v22 = icmp.eq i128 v37, v38")
            }
            Type::Vector(..) => "v30 = bits i128 v20\n  v31 = bits i128 v21\n  v22 = icmp.eq i128 v30, v31".into(),
            t if t.is_float() => {
                let to = if t == Type::F32 { Type::I32 } else { Type::I64 };
                format!("v30 = bits {to} v20\n  v31 = bits {to} v21\n  v32 = icmp.eq {to} v30, v31\n  v33 = fcmp.ne {t} v20, v20\n  v34 = fcmp.ne {t} v21, v21\n  v35 = and i8 v33, v34\n  v22 = or i8 v32, v35")
            }
            t => format!("v22 = icmp.eq {t} v20, v21"),
        };
        let _ = write!(out, "
fn @case{k} (v0: ptr, v1: ptr, v2: i64) -> i64 {{
  slot s0 32 align 16
  slot s1 256 align 16
  slot s2 8 align 256
b0:
  v3 = int i64 0
  jump b1(v3)
b1(v4: i64):
  v5 = icmp.ult i64 v4, v2
  br v5, b2, b4
b2:
  v6 = offset v0, v4 * 48
  v10 = load {x} v6
  v11 = load {y} v6+16
  v12 = load {z} v6+32
  {text}
  v7 = offset v1, v4 * 16
  v21 = load {t} v7
  {same}
  v8 = int i64 1
  v9 = add i64 v4, v8
  br v22, b1(v9), b3
b3:
  return v4
b4:
  v13 = int i64 -1
  return v13
}}
");
        let _ = write!(main, "  v{0} = addr @{rows}\n  v{1} = addr @{expected}\n  v{2} = int i64 {n}\n  v{3} = call @case{k}(v{0}, v{1}, v{2})\n  store i64 v{3}, @results+{at}\n", 10 + 4 * k, 11 + 4 * k, 12 + 4 * k, 13 + 4 * k, n = c.rows.len(), at = 8 * k);
    }
    let _ = write!(out, "
fn import @write c (i32, ptr, i64) -> i64

fn export @main c (v0: i32, v1: ptr) -> i32 {{
b0:
{main}  v2 = int i32 1
  v3 = addr @results
  v4 = int i64 {}
  v5 = call @write(v2, v3, v4)
  v6 = int i32 0
  return v6
}}
", 8 * cases.len());
    out
}

/// The machines for Linux whose programs this one can link and run.
fn machines() -> Vec<&'static Target> {
    TARGETS.iter().filter(|t| t.system == System::Linux).filter(|t| {
        let there = Tools::of(t).and_then(|_| runner(t, Path::new("")));
        there.as_ref().err().iter().for_each(|e| println!("{t} is not tested: {e}"));
        there.is_ok()
    }).collect()
}

/// What a module writes when each backend compiles it for each machine, and when it is interpreted.
fn outputs(m: &opoka_lir::Module, name: &str) -> Vec<(String, Vec<u8>)> {
    let dir = std::env::temp_dir().join(format!("opoka-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (object, program) = (dir.join("a.o"), dir.join("a"));
    let mut outputs = Vec::new();
    for target in machines() {
        let m = &opoka_lir::Module { target, ..m.clone() };
        let run = || {
            Tools::of(target).unwrap().executable(&[&object], &["m".into()], &program).unwrap();
            let done = runner(target, &program).unwrap().output().unwrap();
            assert!(done.status.success(), "{target}: {:?}", done.status);
            done.stdout
        };
        std::fs::write(&object, opoka_codegen_cranelift::object(m, name, None).unwrap_or_else(|e| panic!("{e}")).object).unwrap();
        outputs.push((format!("Cranelift for {target}"), run()));
        match opoka_codegen_llvm::available() {
            Ok(_) => {
                let text = dir.join("a.ll");
                std::fs::write(&text, opoka_codegen_llvm::text(m, name, None).unwrap_or_else(|e| panic!("{e}"))).unwrap();
                opoka_codegen_llvm::compile(&text, &object, target, None).unwrap_or_else(|e| panic!("{e}"));
                outputs.push((format!("LLVM for {target}"), run()));
            }
            Err(e) => println!("LLVM is not tested: {e}"),
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
    let (status, seen) = opoka_lir::run::run_main(m, &[], u64::MAX);
    assert_eq!(status, Ok(0));
    outputs.push(("the interpreter".into(), seen.output[0].1.clone()));
    outputs
}

/// Nobody knows what a load of memory gives that nothing has written, but it gives one number. For LLVM,
/// this is `undef`, which can be another one at each use, and then an equation does not hold.
#[test]
fn a_load_gives_one_number() {
    let m = opoka_lir::parse("lir 1
data @result write align 8 = zero 8
fn import @malloc c (i64) -> ptr
fn import @write c (i32, ptr, i64) -> i64

fn export @main c () -> i32 {
b0:
  v0 = int i64 64
  v1 = call @malloc(v0)
  v2 = load i64 v1 unwritten
  v3 = int i64 1
  v4 = int i64 3
  v5 = add i64 v2, v3
  v6 = mul i64 v5, v5
  v7 = mul i64 v6, v5
  v8 = mul i64 v2, v2
  v9 = mul i64 v8, v2
  v10 = mul i64 v8, v4
  v11 = mul i64 v2, v4
  v12 = add i64 v9, v10
  v13 = add i64 v12, v11
  v14 = add i64 v13, v3
  v15 = icmp.eq i64 v14, v7
  store i8 v15, @result
  v16 = int i32 1
  v17 = addr @result
  v18 = int i64 1
  v19 = call @write(v16, v17, v18)
  v20 = int i32 0
  return v20
}
").unwrap();
    for (how, output) in outputs(&m, "unwritten") {
        assert_eq!(output, [1], "{how}: (x + 1)^3 is not x^3 + 3x^2 + 3x + 1");
    }
}

/// `cold` is only a hint, also where a backend has no use for it.
#[test]
fn the_first_block_can_be_cold() {
    let m = opoka_lir::parse("lir 1
data @text align 1 = \"x\"
fn import @write c (i32, ptr, i64) -> i64

fn export @main c () -> i32 {
b0 cold:
  v0 = int i32 1
  v1 = addr @text
  v2 = int i64 1
  v3 = call @write(v0, v1, v2)
  v4 = int i32 0
  return v4
}
").unwrap();
    for (how, output) in outputs(&m, "cold") {
        assert_eq!(output, b"x", "{how}");
    }
}

#[test]
fn operations_do_what_they_say() {
    let mut cases = cases();
    // The last one is wrong on purpose in its sixth row: this has to be found.
    let rows: Vec<[Bits; 3]> = (0..10).map(|k| [k, 1, 0]).collect();
    cases.push(Case { name: "wrong".into(), inputs: [Type::I64; 3], output: Type::I64, text: "{r} = add i64 {a}, {b}".into(), expected: (0..10).map(|k| if k == 5 { 0 } else { k + 1 }).collect(), rows });
    let text = module(&cases);
    let m = opoka_lir::parse(&text).unwrap_or_else(|e| panic!("{e}: {}", text.lines().nth(e.line - 1).unwrap_or("")));
    let mut wrong = Vec::new();
    for (how, output) in &outputs(&m, "operations") {
        let results: Vec<i64> = output.chunks(8).map(|b| i64::from_le_bytes(b.try_into().unwrap())).collect();
        assert_eq!(results.len(), cases.len());
        assert_eq!(results.last(), Some(&5), "a wrong result is not found");
        for (c, r) in cases.iter().zip(&results).rev().skip(1) {
            if *r >= 0 {
                let row = c.rows[*r as usize];
                wrong.push(format!("{how}: {}: {:#x}, {:#x}, {:#x} should give {:#x}", c.name, row[0], row[1], row[2], c.expected[*r as usize]));
            }
        }
    }
    cases.pop();
    let rows: usize = cases.iter().map(|c| c.rows.len()).sum();
    println!("{} operations, {rows} rows", cases.len());
    assert!(wrong.is_empty(), "{} of {} operations are wrong:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
    assert!(cases.len() > 600, "{}", cases.len());
}
