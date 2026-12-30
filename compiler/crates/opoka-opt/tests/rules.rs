//! Every rule in `rules.txt` is right for all numbers of 8 bits, and its proof for all widths is on
//! record. Rules that are wrong are found, by numbers and by the solver.

use opoka_lir::fold::{mask, Bits};
use opoka_lir::{Compare, Type};
use opoka_opt::prove::{prove, Proof, Record};
use opoka_opt::rules::{exchanged, opposite, read, Rule};
use opoka_opt::simplify::implied;

const RULES: &str = include_str!("../rules.txt");

/// Numbers at the edges of a type, and some between them.
fn some(ty: Type) -> Vec<Bits> {
    let (all, n) = (mask(ty), ty.bits());
    let mut out: Vec<Bits> = [0, 1, 2, 3, 5, 7, 8, 9, 15, 16, 31, 100].into_iter().chain([all, all - 1, all - 2, all / 2, all / 2 + 1, all / 2 + 2, all / 3, 1 << (n / 2), (1 << (n / 2)) - 1, all - 16]).collect();
    out.sort();
    out.dedup();
    out
}

/// Numbers for which a rule is wrong, if there are any among those that are tried: all numbers of 8 bits
/// where there are at most two letters, and some of them otherwise.
fn counterexample(r: &Rule) -> Option<String> {
    for types in r.types(&[Type::I8, Type::I16, Type::I32]) {
        let (values, constants) = r.letters(&types);
        let letters: Vec<Type> = values.iter().chain(&constants).copied().collect();
        let choices: Vec<Vec<Bits>> = letters.iter().map(|t| if letters.len() <= 2 && *t == Type::I8 { (0..256).collect() } else { some(*t) }).collect();
        for p in r.predicates() {
            let mut at = vec![0; letters.len()];
            loop {
                let given: Vec<Bits> = at.iter().zip(&choices).map(|(i, c)| c[*i]).collect();
                let (v, c) = given.split_at(values.len());
                if r.is_wrong_for(v, c, &types, p) {
                    return Some(format!("{types:?}, {}, values {v:?}, constants {c:?}", p.map_or("", Compare::name)));
                }
                // The next combination.
                let Some(k) = (0..at.len()).find(|k| at[*k] + 1 < choices[*k].len()) else { break };
                at[k] += 1;
                at[..k].fill(0);
            }
        }
    }
    None
}

#[test]
fn rules_are_right_for_small_numbers() {
    let rules = read(RULES).unwrap_or_else(|e| panic!("{e}"));
    let wrong: Vec<String> = rules.iter().filter_map(|r| counterexample(r).map(|c| format!("{}: {}\n    {c}", r.name, r.text))).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    println!("{} rules", rules.len());
}

#[test]
fn wrong_rules_are_found() {
    let rules = read("\
a: (add x 0) => 0
b: (udiv x C) => (lshr x {log2(C)})
c: (sub x y) => (sub y x)
d: (icmp.slt (add x C) D) => (icmp.slt x {D - C})
e: (sext (reduce:S x)) => (sext x)
f: (lshr (shl x C) D) => (lshr x {D - C}) if C u< width
g: (icmp.?P x y) => (icmp.!P x y)
h: (mul x C) => (shl x {log2(C)}) if C != 0
i: (udiv (mul x y) y) => x
j: (select c x y) => (select c y x)
k: (add x 0) => (udiv (mul x x) x)
").unwrap();
    for r in &rules {
        assert!(counterexample(r).is_some(), "{} is wrong, and no number shows it", r.name);
    }
    // The solver says the same, with an example, if there is one here.
    for r in &rules {
        match prove(r, "z3", 20) {
            Ok(p) => assert!(matches!(p, Proof::Wrong(_)), "{}: {p:?}", r.name),
            Err(e) => return println!("{e}"),
        }
    }
}

/// A proof is about one text of a rule. If that changes, the proof has to be made again:
/// `opc rules --record rules.proved`.
#[test]
fn proofs_are_on_record() {
    let proved = Record::read(include_str!("../rules.proved"));
    let open: Vec<String> = read(RULES).unwrap().into_iter().filter(|r| !proved.has(r)).map(|r| r.name).collect();
    assert!(open.is_empty(), "no proof is on record for {open:?}");
}

#[test]
fn comparisons_have_opposites() {
    for &p in Compare::ALL {
        for a in 0..=255 {
            for b in 0..=255 {
                let holds = |p, a, b| opoka_lir::fold::holds(p, Type::I8, a, b);
                assert_eq!(holds(p, a, b), !holds(opposite(p), a, b), "{} {a} {b}", p.name());
                assert_eq!(holds(p, a, b), holds(exchanged(p), b, a), "{} {a} {b}", p.name());
                for &q in Compare::ALL {
                    if holds(p, a, b) && let Some(yes) = implied(p, q) {
                        assert_eq!(holds(q, a, b), yes, "{} says {} is {yes}, but not for {a} {b}", p.name(), q.name());
                    }
                }
            }
        }
    }
}

#[test]
fn what_is_no_rule() {
    for (text, expected) in [
        ("a (add x 0) => x", "line 1: a rule begins with its name and `: `"),
        ("a: x => x", "line 1: a pattern is an operation"),
        ("// first\na: (add x 0) => y", "line 2: the replacement has a letter that the pattern does not have"),
        ("a: (add x) => x", "line 1: `add` has 2 operands"),
        ("a: (fadd x y) => (fadd y x)", "line 1: there is no operation `fadd` on whole numbers"),
        ("a: (add x C) => {D}", "line 1: the pattern has no constant `D`"),
        ("a: (icmp.!P x y) => (icmp.?P x y)", "line 1: `!P` and `~P` belong into the replacement"),
        ("a: (icmp.ult x y) => (icmp.!P x y)", "line 1: the pattern has no comparison `?P`"),
        ("a: (add x 0) => (reduce (uext x))", "line 1: the pattern does not say which type a part of the replacement has"),
        ("a: (add x 0) => x if power(x)", "line 1: `x` is no number"),
        ("a: (add x 0) => x\na: (sub x 0) => x", "line 2: the name `a` is there twice"),
        ("a: (add x 0) => x y", "line 1: `y` is left over"),
        ("a: (add x (sub y 1) => x", "line 1: a value is expected before `=> x`"),
        ("a: (add x (sub y 1)", "line 1: a `)` is missing"),
    ] {
        assert_eq!(read(text).unwrap_err(), expected, "{text}");
    }
}
