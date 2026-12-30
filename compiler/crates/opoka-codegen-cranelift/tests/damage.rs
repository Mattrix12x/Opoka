//! Whatever a text says, it is read or refused with a message, and what the verifier accepts gets machine
//! code or a message. Nothing crashes. The texts come from a file that has every operation: single
//! functions of it, with lines or tokens that are left out, repeated, exchanged or replaced.
//!
//! `DAMAGE=100000 cargo test --release --test damage` tries more of them than each test run does.

use opoka_codegen_cranelift::object;
use opoka_lir::lex::tokens;
use opoka_lir::{parse, verify, Linkage};
use std::panic::{catch_unwind, AssertUnwindSafe};

/// The same pseudo-random numbers in every run.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }
}

const NUMBERS: &[&str] = &["0", "1", "-1", "2", "3", "7", "8", "16", "64", "255", "256", "-129", "4096", "65536", "2147483647", "2147483648", "-2147483648", "4294967295", "9223372036854775807", "-9223372036854775808", "18446744073709551615", "170141183460469231731687303715884105728", "340282366920938463463374607431768211455", "0x7ff8000000000001", "1.5", "1e300"];
const TYPES: &[&str] = &["i8", "i16", "i32", "i64", "i128", "f32", "f64", "ptr", "i8x16", "i16x8", "i32x4", "i64x2", "f32x4", "f64x2", "i32x2", "i8x64", "ptr1"];
/// Operations that are written alike.
const ALIKE: &[&[&str]] = &[
    &["add", "sub", "mul", "sdiv", "udiv", "srem", "urem", "and", "or", "xor", "shl", "ashr", "lshr", "smin", "umin", "smax", "umax", "fadd", "fsub", "fmul", "fdiv", "frem", "copysign", "icmp.eq", "icmp.slt", "icmp.uge", "fcmp.lt", "fcmp.ne"],
    &["neg", "not", "popcnt", "clz", "ctz", "bswap", "bitrev", "fneg", "fabs", "sqrt", "floor", "ceil", "ftrunc", "nearest", "splat"],
    &["reduce", "sext", "uext", "fpromote", "fdemote", "sint.to.float", "uint.to.float", "float.to.sint", "float.to.uint", "bits", "int.to.ptr", "ptr.to.int", "space"],
    &["sadd.over", "uadd.over", "ssub.over", "usub.over", "smul.over", "umul.over"],
    &["atomic.swap", "atomic.add", "atomic.sub", "atomic.and", "atomic.or", "atomic.xor", "atomic.smin", "atomic.umin", "atomic.smax", "atomic.umax"],
    &["relaxed", "acquire", "release", "acq_rel", "seq_cst"],
    &["load", "atomic.load", "store", "atomic.store"],
    &["v0", "v1", "v2", "v3", "v4", "v5", "v6", "v7", "v8", "v9", "v10", "v11", "v12"],
    &["b0", "b1", "b2", "b3", "b4"],
    &["s0", "s1", "v0", "@table", "@bytes", "@errno", "@empty"],
    &["likely", "unlikely"],
    &["trap", "unreachable", "return", "jump b1"],
    &["constant", "volatile", "align 1", "align 16", "align 3", "range 0..5"],
    &["noalias", "readonly", "nonnull", "zext", "sext", "bytes 8", "align 8", "range 1..3"],
];

/// What this backend does not have (`docs/IR.md`, section 4).
const LIMITS: &[&str] = &["this machine has no address space ", "this backend has vectors of 16 bytes only", "inline assembly: "];

/// The parts of a text: each token with the space behind it.
fn parts_of(text: &str) -> Option<Vec<String>> {
    let at: Vec<usize> = tokens(text).ok()?.iter().map(|t| t.1).collect();
    Some(at.windows(2).map(|w| text[w[0]..w[1]].to_string()).collect())
}

/// The text with a change, most often one that leaves its form right.
fn damaged(text: &str, r: &mut Random) -> String {
    let mut lines: Vec<String> = text.lines().map(|l| format!("{l}\n")).collect();
    if lines.is_empty() {
        return String::new();
    }
    // Most often in the body of the function.
    let body = lines.iter().position(|l| l.trim_end().ends_with('{')).unwrap_or(0);
    let from = if r.below(6) == 0 { 0 } else { body.min(lines.len() - 1) };
    let i = from + r.below(lines.len() - from);
    let kind = r.below(16);
    match kind {
        0 => {
            lines.remove(i);
            return lines.concat();
        }
        1 => {
            let k = r.below(lines.len());
            lines.swap(i, k);
            return lines.concat();
        }
        2 => {
            lines.truncate(i + 1);
            let l = &mut lines[i];
            l.truncate(r.below(l.len()));
            return lines.concat();
        }
        _ => {}
    }
    let Some(mut parts) = parts_of(&lines[i]).filter(|p| !p.is_empty()) else { return text.to_string() };
    let k = r.below(parts.len());
    let old = parts[k].trim_end().to_string();
    let families: Vec<&[&str]> = ALIKE.iter().copied().filter(|f| f.contains(&old.as_str())).collect();
    let family = r.one(if families.is_empty() { ALIKE } else { &families });
    match kind {
        3 => parts[k].clear(),
        4 => parts[k] = parts[k].repeat(2),
        5 => {
            let other = r.below(parts.len());
            parts.swap(k, other);
        }
        _ if TYPES.contains(&old.as_str()) => {
            let new = r.one(TYPES);
            // Everywhere in the line, or only here.
            let all = r.below(4) != 0;
            for (n, p) in parts.iter_mut().enumerate() {
                if p.trim_end() == old && (all || n == k) {
                    *p = p.replacen(&old, new, 1);
                }
            }
        }
        _ if !families.is_empty() => parts[k] = parts[k].replacen(&old, r.one(family), 1),
        _ if old.starts_with(|c: char| c.is_ascii_digit() || c == '-') => parts[k] = parts[k].replacen(&old, r.one(NUMBERS), 1),
        _ => parts[k] = format!("{} {}", r.one(family), parts[k]),
    }
    lines[i] = parts.concat();
    lines.concat()
}

#[test]
fn damaged_texts_never_crash() {
    let all = parse(include_str!("../../opoka-lir/tests/all.lir")).unwrap();
    // Each function alone, with the others only declared.
    let texts: Vec<String> = (0..all.functions.len())
        .filter(|i| all.functions[*i].is_defined())
        .map(|i| {
            let mut m = all.clone();
            for (k, f) in m.functions.iter_mut().enumerate().filter(|f| f.0 != i) {
                if f.is_defined() {
                    f.blocks.clear();
                    f.values.clear();
                    f.slots.clear();
                    f.linkage = Linkage::Import;
                    f.name = format!("other{k}");
                }
            }
            // And only those that it needs.
            let text = m.to_string();
            let name = |line: &str| line.split_whitespace().find(|w| w.starts_with('@')).unwrap_or("").to_string();
            let needed = |line: &&str| !(line.starts_with("fn import") || line.starts_with("data")) || text.matches(&name(line)).count() > 1;
            let text: String = text.lines().filter(needed).map(|l| format!("{l}\n")).collect();
            assert_eq!(verify(&parse(&text).unwrap()), []);
            text
        })
        .collect();
    let rounds = std::env::var("DAMAGE").ok().and_then(|n| n.parse().ok()).unwrap_or(4000);
    let mut r = Random(0x2545_F491_4F6C_DD1D);
    let (mut refused, mut invalid, mut limits, mut made) = (0, 0, 0, 0);
    for round in 0..rounds {
        let mut text = damaged(&texts[round % texts.len()], &mut r);
        for _ in 0..r.below(3) {
            text = damaged(&text, &mut r);
        }
        let done = catch_unwind(AssertUnwindSafe(|| {
            let Ok(m) = parse(&text) else { return 0 };
            if !verify(&m).is_empty() {
                return 1;
            }
            let Err(e) = object(&m, "damaged", None) else { return 3 };
            // Anything else would be a mistake that only Cranelift has noticed.
            assert!(LIMITS.iter().any(|l| e.contains(l)), "{e}");
            2
        }));
        *match done {
            Ok(0) => &mut refused,
            Ok(1) => &mut invalid,
            Ok(2) => &mut limits,
            Ok(_) => &mut made,
            Err(_) => panic!("this text of round {round} makes the compiler crash:\n{text}"),
        } += 1;
    }
    println!("{rounds} texts: {refused} not read, {invalid} not valid, {limits} beyond this backend, {made} compiled");
    assert!(refused > rounds / 10 && invalid > rounds / 50 && limits > rounds / 50 && made > rounds / 20);
}
