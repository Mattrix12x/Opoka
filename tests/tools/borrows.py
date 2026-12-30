#!/usr/bin/env python3
"""Compares the ownership check with Rust's borrow checker on random programs.

    borrows.py --opc PATH [--seed N] [--count N] [--rounds N] [--show N] [--plain | --nested]

Each function is generated once and written in both languages. The two should accept and refuse the same
ones. Opoka's rules differ in one respect: a `ref struct` has one dependence for all that it holds (MEM-17),
so the programs hold one borrow in each. A function that only Rust refuses would mean that Opoka's check
misses something; one that only Opoka refuses, that it is stricter than it has to be.

A function that only Rust refuses is looked at again, for known differences:

- Rust takes `v.r = x` for a use of `v`, so that what the old `v.r` borrowed stays borrowed until there,
  although nothing reads it. The second time, it is written as `v = R { r: x }`, or if `v.r` holds no borrow and the
  complaint is about `x`, as `x` alone. So is a call that stores
  `x` in `v`, because Rust takes what has been copied out of `v` before for something that changes too.
- Rust borrows the receiver of `v.set(x)` before it reads `x`, and lends `r` in `f(r, x)`. Opoka reads `x` first
  (MEM-16). The second time, `x` is read into a variable before the call.
- `let v = r;` lends an exclusive borrow `r` in Opoka if the type is written, and so do an assignment and a field (MEM-15). The
  second time, Rust gets `&mut *r` there.
- Rust gives a variable one set of loans for all its values. Opoka goes by what it holds at each point, as
  Rust's coming checker does (Polonius). It exists in two forms, and what both refuse counts.
- Rust refuses `v = f(&mut v)` when the result borrows from `v`, even if nothing uses `v` again. The same holds for
  `v = f(w)` if `w` borrows `v` and is not used again either, and for a part of `v`.
- Once something has been copied from `a` to `b`, what is stored in `a` later counts for `b` as well, as long as both
  are used. No form of Rust's checker can say that this is all, so such functions are printed and counted, and are a
  failure only if they are more than one in 2,000. They were looked at by hand (TD-124).

The other way round there is one such difference: in `v.1.push(&*p)`, Rust has borrowed `v.1` and is done with `v`
when it reads `p`. Opoka still needs `v`, and with it what `v.0` holds. That is as rare, and counted in the same way.

`--plain` leaves out options, closures, views, methods and nested borrows. `--nested` adds borrows of values that
borrow themselves, in structs, behind other borrows, in generic functions and in closures. There, Rust keeps
apart what a struct in Opoka has one dependence for, so Opoka is allowed to refuse more. The exit code is 1 if
there is a difference that is not one of these. It needs `rustc`.
"""
import argparse
import json
import os
import random
import re
import subprocess
import tempfile

Opoka = """struct S {
    a: u32,
    b: u32,
}

struct D {
    a: u32,
}

impl Drop for D {
    fn drop(&mut self) effects [] {
    }
}

ref struct R {
    r: &S,
}

ref struct W {
    w: &mut S,
}

ref struct N {
    r: &S,
}

impl Drop for N {
    fn drop(&mut self) effects [] {
    }
}

impl S {
    fn get(&self) effects [] -> u32 {
        return self.a;
    }

    fn set(&mut self, to: u32) effects [] {
        self.a = to;
    }

    fn view(&self) effects [] -> &u32 in self {
        return &self.a;
    }

    fn slot(&mut self) effects [] -> &mut u32 in self {
        return &mut self.b;
    }
}

fn c() effects [] -> bool {
    return true;
}

fn use_i(x: u32) effects [] {
}

fn use_s(x: &S) effects [] {
}

fn use_r(x: &R) effects [] {
}

fn use_o(x: Option[&S]) effects [] {
}

fn use_v(x: Span[S]) effects [] {
}

fn use_t(x: (&S, u32)) effects [] {
}

fn bump(x: &mut S) effects [] {
}

fn bump_i(x: &mut u32) effects [] {
}

fn bump_r(x: &mut R) effects [] {
}

fn bump_w(x: &mut W) effects [] {
}

fn fill(x: SpanMut[S]) effects [] {
}

fn take_s(x: S) effects [] {
}

fn take_d(x: D) effects [] {
}

fn take_r(x: R) effects [] {
}

fn take_w(x: W) effects [] {
}

fn take_n(x: N) effects [] {
}

fn take_o(x: Option[&mut S]) effects [] {
}

fn take_q(x: Option[S]) effects [] {
}

fn pick(x: &S, y: &S) effects [] -> &S in x {
    return x;
}

fn either(x: &S, y: &S) effects [] -> &S in [x, y] {
    return y;
}

fn field(x: &mut S) effects [] -> &mut u32 in x {
    return &mut x.a;
}

fn part(x: &S) effects [] -> &u32 in x {
    return &x.b;
}

fn store(to: &mut R in v, v: &S) effects [] {
    to.r = v;
}

fn held(x: &R) effects [] -> &S in *x {
    return x.r;
}

fn inner(x: &mut W) effects [] -> &mut S in x {
    return &mut *x.w;
}

fn use_l(x: &Vec[&S]) effects [] {
}

fn use_ss(x: & &S) effects [] {
}

fn use_ll(x: &Vec[Vec[&S]]) effects [] {
}

fn bump_l(x: &mut Vec[&S]) effects [] {
}

fn take_l(x: Vec[&S]) effects [alloc, trap] {
}

fn take_ll(x: Vec[Vec[&S]]) effects [alloc, trap] {
}

fn take_lm(x: Vec[&mut S]) effects [alloc, trap] {
}

fn take_ln(x: Vec[N]) effects [alloc, trap] {
}

fn put[ref T](to: &mut Vec[T] in x, x: T) effects [alloc, trap] {
    to.push(x);
}

fn last_of[ref T](x: &Vec[T]) effects [trap] -> &T in x {
    return &x[x.len() - 1];
}

fn exchange[ref T](a: &mut Vec[T] in *b, b: &mut Vec[T] in *a) effects [] {
}

fn list[ref T](x: T) effects [alloc, trap] -> Vec[T] in x {
    var out: Vec[T] = Vec.new();
    out.push(x);
    return out;
}

"""

NESTED_OPOKA = """ref struct J {
    out: &mut R,
}

ref struct G[ref T] {
    list: &mut Vec[T],
}

ref struct H {
    p: Option[&S],
    s: S,
}

ref struct Hm {
    p: Option[&mut S],
    s: S,
}

fn take_h(x: H) effects [] {
}

fn use_h(x: &H) effects [] {
}

fn take_hm(x: Hm) effects [] {
}

fn bump_h(x: &mut H) effects [] {
}

fn keep_h(x: &mut H in s, s: &S) effects [] {
    x.p = Option.some(s);
}

fn own_h(x: &mut H) effects [] -> &S in x {
    return &x.s;
}

trait Feed {
    fn feed(&mut self in x, x: &S) effects [alloc, trap];
}

impl Feed for J {
    fn feed(&mut self in x, x: &S) effects [alloc, trap] {
        self.out.r = x;
    }
}

impl Feed for G[&S] {
    fn feed(&mut self in x, x: &S) effects [alloc, trap] {
        self.list.push(x);
    }
}

fn use_j(x: &J) effects [] {
}

fn take_j(x: J) effects [] {
}

fn take_g(x: G[&S]) effects [] {
}

fn bump_j(x: &mut J) effects [] {
}

fn feed(to: &mut J in x, x: &S) effects [] {
    to.out.r = x;
}

fn eat(to: J in x, x: &S) effects [] {
    to.out.r = x;
}

fn deep(to: &mut &mut R in x, x: &S) effects [] {
    to.r = x;
}

fn out(x: &mut J) effects [] -> &mut R in x {
    return &mut *x.out;
}

fn whole(x: J) effects [] -> &mut R in x {
    return x.out;
}

fn feed_any[ref T: Feed](to: &mut T in x, x: &S) effects [alloc, trap] {
    to.feed(x);
}

fn feed_dyn(to: &mut dyn Feed in x, x: &S) effects [alloc, trap] {
    to.feed(x);
}

fn go[ref T, ref U, F: FnMut(T, U) effects [alloc, trap]](
    t: T in u,
    u: U in t,
    f: F,
) effects [alloc, trap] {
    var g: F = f;
    g(t, u);
}

fn apply[ref U](u: U, f: &mut fn(U)) {
    f(u);
}

"""

RUST = """#![allow(warnings)]
struct S { a: u32, b: u32 }
struct D { a: u32 }
struct M<T>(T); // `M(x).0` moves even a `&mut`, which Rust would otherwise reborrow
impl Drop for D { fn drop(&mut self) {} }
struct R<'a> { r: &'a S }
struct W<'a> { w: &'a mut S }
struct N<'a> { r: &'a S }
impl<'a> Drop for N<'a> { fn drop(&mut self) {} }
impl S {
    fn get(&self) -> u32 { self.a }
    fn set(&mut self, to: u32) { self.a = to; }
    fn view(&self) -> &u32 { &self.a }
    fn slot(&mut self) -> &mut u32 { &mut self.b }
}
fn c() -> bool { true }
fn use_i(x: u32) {}
fn use_s(x: &S) {}
fn use_r(x: &R) {}
fn use_o(x: Option<&S>) {}
fn use_v(x: &[S]) {}
fn use_t(x: (&S, u32)) {}
fn bump(x: &mut S) {}
fn bump_i(x: &mut u32) {}
fn bump_r(x: &mut R) {}
fn bump_w(x: &mut W) {}
fn fill(x: &mut [S]) {}
fn take_s(x: S) {}
fn take_d(x: D) {}
fn take_r(x: R) {}
fn take_w(x: W) {}
fn take_n(x: N) {}
fn take_o(x: Option<&mut S>) {}
fn take_q(x: Option<S>) {}
fn pick<'a>(x: &'a S, y: &S) -> &'a S { x }
fn either<'a>(x: &'a S, y: &'a S) -> &'a S { y }
fn field<'a>(x: &'a mut S) -> &'a mut u32 { &mut x.a }
fn part<'a>(x: &'a S) -> &'a u32 { &x.b }
fn store<'a>(to: &mut R<'a>, v: &'a S) { to.r = v; }
fn held<'a>(x: &R<'a>) -> &'a S { x.r }
fn inner<'a, 'b>(x: &'a mut W<'b>) -> &'a mut S { &mut *x.w }
fn use_l(x: &Vec<&S>) {}
fn use_ss(x: &&S) {}
fn use_ll(x: &Vec<Vec<&S>>) {}
fn bump_l(x: &mut Vec<&S>) {}
fn take_l(x: Vec<&S>) {}
fn take_ll(x: Vec<Vec<&S>>) {}
fn take_lm(x: Vec<&mut S>) {}
fn take_ln(x: Vec<N>) {}
fn put<T>(to: &mut Vec<T>, x: T) { to.push(x); }
fn last_of<T>(x: &Vec<T>) -> &T { &x[x.len() - 1] }
fn exchange<T>(a: &mut Vec<T>, b: &mut Vec<T>) {}
fn list<T>(x: T) -> Vec<T> { vec![x] }
"""

NESTED_RUST = """
struct J<'a, 'b> { out: &'a mut R<'b> }
struct G<'a, T> { list: &'a mut Vec<T> }
struct H<'a> { s: S, p: Option<&'a S> }
struct Hm<'a> { s: S, p: Option<&'a mut S> }
fn take_h(x: H) {}
fn use_h(x: &H) {}
fn take_hm(x: Hm) {}
fn bump_h(x: &mut H) {}
fn keep_h<'a>(x: &mut H<'a>, s: &'a S) { x.p = Some(s); }
fn own_h<'x>(x: &'x mut H) -> &'x S { &x.s }
trait Feed<'b> { fn feed(&mut self, x: &'b S); }
impl<'a, 'b> Feed<'b> for J<'a, 'b> { fn feed(&mut self, x: &'b S) { self.out.r = x; } }
impl<'a, 'b> Feed<'b> for G<'a, &'b S> { fn feed(&mut self, x: &'b S) { self.list.push(x); } }
fn use_j(x: &J) {}
fn take_j(x: J) {}
fn take_g(x: G<&S>) {}
fn bump_j(x: &mut J) {}
fn feed<'b>(to: &mut J<'_, 'b>, x: &'b S) { to.out.r = x; }
fn eat<'b>(to: J<'_, 'b>, x: &'b S) { to.out.r = x; }
fn deep<'b>(to: &mut &mut R<'b>, x: &'b S) { to.r = x; }
fn out<'a, 'b>(x: &'a mut J<'_, 'b>) -> &'a mut R<'b> { &mut *x.out }
fn whole<'a, 'b>(x: J<'a, 'b>) -> &'a mut R<'b> { x.out }
fn feed_any<'b, T: Feed<'b>>(to: &mut T, x: &'b S) { to.feed(x); }
fn feed_dyn<'b>(to: &mut dyn Feed<'b>, x: &'b S) { to.feed(x); }
fn go<T, U, F: FnMut(T, U)>(t: T, u: U, f: F) { let mut g = f; g(t, u); }
fn apply<U>(u: U, f: &mut dyn FnMut(U)) { f(u); }
"""

# Each type with its name in both languages. The names here: `O` is an option of a borrow, `P` of an
# exclusive one, `Q` of a value, `A` an array, `V` and `X` its views, `T` a tuple.
PLAIN = {
    "I": ("u32", "u32"), "S": ("S", "S"), "D": ("D", "D"), "&S": ("&S", "&S"), "&mS": ("&mut S", "&mut S"), "&I": ("&u32", "&u32"),
    "&mI": ("&mut u32", "&mut u32"), "R": ("R", "R"), "W": ("W", "W"), "N": ("N", "N"),
}
MORE = {
    "O": ("Option[&S]", "Option<&S>"), "P": ("Option[&mut S]", "Option<&mut S>"), "Q": ("Option[S]", "Option<S>"), "A": ("[S; 2]", "[S; 2]"), "V": ("Span[S]", "&[S]"),
    "X": ("SpanMut[S]", "&mut [S]"), "T": ("(&S, u32)", "(&S, u32)"), "&R": ("&R", "&R"), "&mR": ("&mut R", "&mut R"), "&mW": ("&mut W", "&mut W"),
}
LISTS = {
    "E": ("Vec[&S]", "Vec<&S>"), "&E": ("&Vec[&S]", "&Vec<&S>"), "&mE": ("&mut Vec[&S]", "&mut Vec<&S>"), "&&S": ("& &S", "&&S"), "LL": ("Vec[Vec[&S]]", "Vec<Vec<&S>>"),
    "LM": ("Vec[&mut S]", "Vec<&mut S>"), "LN": ("Vec[N]", "Vec<N>"), "OO": ("Option[& &S]", "Option<&&S>"), "VL": ("Span[&S]", "&[&S]"), "TL": ("(&S, Vec[&S])", "(&S, Vec<&S>)"),
}
NESTED = {"J": ("J", "J"), "&mJ": ("&mut J", "&mut J"), "&m&mR": ("&mut &mut R", "&mut &mut R"), "G": ("G[&S]", "G<&S>"), "H": ("H", "H"), "&mH": ("&mut H", "&mut H"), "Hm": ("Hm", "Hm"), "&mHm": ("&mut Hm", "&mut Hm")}
MOVES = {"E", "LL", "LM", "LN", "TL", "&mE", "J", "&mJ", "&m&mR", "G", "H", "&mH", "Hm", "&mHm"} | {"S", "D", "&mS", "&mI", "R", "W", "N", "P", "Q", "A", "X", "&mR", "&mW"}
# What Rust reborrows when a type is expected, and Opoka only as an argument (MEM-15).
EXCLUSIVE = {"&mS", "&mI", "X", "&mR", "&mW", "&mE", "&mJ", "&m&mR", "&mH", "&mHm"}

# How to get a value of each type out of a variable of another: that type, `!` if the variable has to be
# mutable, and the text, or both texts if they differ.
PLAIN_WAYS = {
    "I": ["I {}", "S {}.a", "&S {}.b", "&mS {}.a", "&I *{}", "&mI *{}", "R {}.r.a", "W {}.w.b"],
    "&S": ["S &{}", "S &{}", "&S {}", "&mS &*{}", "R {}.r", "R held(&{})", "N {}.r"],
    "&mS": ["S! &mut {}", "S! &mut {}", "&mS &mut *{}", "W! &mut *{}.w", "W! inner(&mut {})"],
    "&I": ["I &{}", "S &{}.a", "&S &{}.b", "&I {}", "&mS &{}.a"],
    "&mI": ["I! &mut {}", "S! &mut {}.a", "S! &mut {}.b", "&mS &mut {}.a", "&mI &mut *{}"],
}
MORE_WAYS = {
    "I": ["S {}.get()", "&S {}.get()", "&mS {}.get()", "A {}[0].a", "V {}[1].b", "X {}[0].a", "T {}.0.a", "T {}.1", "&R {}.r.a", "&mR {}.r.b", "&mW {}.w.a"],
    "&S": ["A &{}[0]", "V &{}[1]", "X &{}[0]", "T {}.0", "&R {}.r", "&R held({})", "&mR {}.r", "&mR held(&*{})", "&mW &*{}.w"],
    "&mS": ["A! &mut {}[1]", "X &mut {}[0]", "&mW &mut *{}.w", "&mW inner({})"],
    "&I": ["S {}.view()", "&S {}.view()", "&mS {}.view()", "&I {}"],
    "&mI": ["S! {}.slot()", "&mS {}.slot()"],
    "O": ["O {}", "Q {}.as_ref()", "A {}.span().get(0) | {}[..].get(0)", "V {}.get(1)"],
    "P": ["Q! {}.as_mut()", "P! {}.take()"],
    "Q": ["Q! {}.take()"],
    "V": ["A {}.span() | &{}[..]", "V {}", "V {}[0..2] | &{}[0..2]", "X {}.as_span() | &{}[..]"],
    "X": ["A! {}.span_mut() | &mut {}[..]", "X {}[0..2] | &mut {}[0..2]"],
    "T": ["T {}"],
    "&R": ["R &{}", "&R {}", "&mR &*{}"],
    "&mR": ["R! &mut {}", "&mR &mut *{}"],
    "&mW": ["W! &mut {}", "&mW &mut *{}"],
}
LIST_WAYS = {
    "I": ["E {}[0].a", "&E {}[0].b", "&&S {}.a", "&E {}[1].get()"],
    "&S": ["E {}[0]", "E {}[1]", "&E {}[0]", "&mE {}[0]", "&&S *{}", "LL {}[0][1]", "LM &*{}[0]", "VL {}[0]", "TL {}.0", "TL {}.1[0]", "&E *last_of({})"],
    "&mS": ["LM! &mut *{}[0]"],
    "&&S": ["E &{}[0]", "&S &{}", "&E &{}[1]", "&mE &{}[0]", "&&S {}", "LL &{}[0][0]", "&E last_of({})", "TL &{}.0", "VL &{}[1]"],
    "E": ["LL! {}.swap_remove(0)"],
    "&E": ["E &{}", "E &{}", "&E {}", "&mE &*{}", "LL &{}[0]", "TL &{}.1", "LL last_of(&{})"],
    "&mE": ["E! &mut {}", "E! &mut {}", "&mE &mut *{}", "LL! &mut {}[1]", "TL! &mut {}.1"],
    "O": ["E! {}.pop()", "&mE {}.pop()", "OO {}.copied()", "E {}.get(0).copied()", "VL {}.first().copied()"],
    "OO": ["E {}.get(0)", "E {}.first()", "&E {}.get(1)", "VL {}.get(0)", "O {}.as_ref()"],
    "VL": ["E {}.span() | &{}[..]", "&E {}.span() | &{}[..]", "VL {}", "&mE {}.span() | &{}[..]"],
}
NESTED_WAYS = {
    "I": ["J {}.out.r.a", "&mJ {}.out.r.b"],
    "&S": ["J {}.out.r", "&mJ {}.out.r", "&m&mR {}.r", "G {}.list[0]", "H &{}.s", "&mH &{}.s", "Hm &{}.s", "H! own_h(&mut {})", "&mH own_h({})"],
    "&mS": ["H! &mut {}.s", "Hm! &mut {}.s", "&mHm &mut {}.s"],
    "O": ["H {}.p", "&mH {}.p"],
    "P": ["Hm! {}.p.take()", "&mHm {}.p.take()"],
    "&mH": ["H! &mut {}", "&mH &mut *{}"],
    "&mHm": ["Hm! &mut {}", "&mHm &mut *{}"],
    "&mR": ["J! &mut *{}.out", "&mJ &mut *{}.out", "J! out(&mut {})", "&mJ out({})", "&m&mR &mut **{}"],
    "&mJ": ["J! &mut {}", "&mJ &mut *{}"],
    "&m&mR": ["J! &mut {}.out", "&mJ &mut {}.out", "&mR! &mut {}"],
    "&mE": ["G! &mut *{}.list"],
}
# Statements that store something: `{}` is a variable of the first type, then the types of what is stored. After `|`
# comes the text for Rust, after `@` what is tried if Rust alone refuses it, and after `#` what is tried if Rust alone
# refuses what is stored.
LIST_STORES = [
    "E! {}.push(<&S>);", "E! {}.push(<&S>);", "&mE {}.push(<&S>);", "&mE {}.push(<&S>);", "E! {}.insert(0, <&S>);", "LL! {}.push(<E>);", "LL! {}[0].push(<&S>);", "LM! {}.push(<&mS>);",
    "LN! {}.push(<N>);", "E! {}[0] = <&S>;", "&mE {}[1] = <&S>;", "E! {}.clear();", "TL! {}.1.push(<&S>);", "E! put(&mut {}, <&S>);", "&mE put({}, <&S>);", "LL! put(&mut {}, <E>);",
    "E! exchange(&mut {}, <&mE>);", "&mE exchange({}, <&mE>);", "LL use_ll(&{});", "LL use_ll(&{});",
]
NESTED_STORES = [
    "J! feed(&mut {}, <&S>);", "&mJ feed({}, <&S>);", "J! {}.out.r = <&S>;", "&mJ {}.out.r = <&S>;", "&m&mR deep({}, <&S>);", "&m&mR {}.r = <&S>;", "&mR! deep(&mut {}, <&S>);", "G! {}.list.push(<&S>);",
    "J! feed_any(&mut {}, <&S>);", "G! feed_any(&mut {}, <&S>);", "&mJ feed_any({}, <&S>);", "J! feed_dyn(&mut {}, <&S>);", "G! feed_dyn(&mut {}, <&S>);", "G! {}.feed(<&S>);", "&mJ {}.feed(<&S>);",
    "H! {}.p = Option.some(&{}.s); | {}.p = Some(&{}.s);", "&mH {}.p = Option.some(&{}.s); | {}.p = Some(&{}.s);", "H! {}.p = <O>; @ {} = H { p: <O>, s: S { a: 1, b: 2 } };", "&mH {}.p = <O>; @ *{} = H { p: <O>, s: S { a: 1, b: 2 } };", "H! {}.s.a = <I>; # use_i(<I>);", "&mH {}.s.a = <I>; # use_i(<I>);",
    "H! {}.s = <S>; # take_s(<S>);", "H! keep_h(&mut {}, <&S>);", "&mH keep_h({}, <&S>);", "Hm! {}.p = Option.some(&mut {}.s); | {}.p = Some(&mut {}.s);", "Hm! {}.p = <P>; @ {} = Hm { p: <P>, s: S { a: 1, b: 2 } };",
    "&mHm {}.p = Option.some(&mut {}.s); | {}.p = Some(&mut {}.s);", "&mHm {}.p = <P>; @ *{} = Hm { p: <P>, s: S { a: 1, b: 2 } };", "Hm! {}.s.a = <I>; # use_i(<I>);", "H use_o({}.p);", "Hm use_s(&{}.s);",
    "&mR go(&mut *{}, <&S>, fn (a: &mut R in b, b: &S) { a.r = b; }); | go(&mut *{}, <&S>, |a, b| { a.r = b; });",
    "&mE go(&mut *{}, <&S>, fn (a: &mut Vec[&S] in b, b: &S) { a.push(b); }); | go(&mut *{}, <&S>, |a, b| { a.push(b); });",
]
# What a value of a type is usually made of.
NEEDS = {"&mH": "H", "&mHm": "Hm", "J": "R", "&mJ": "J", "&m&mR": "J", "G": "E", "&mE": "E", "&mR": "R", "&E": "E", "TL": "E", "LL": "E", "OO": "E", "VL": "E", "&&S": "E"}
PLAIN_CALLS = {"&S": ["pick &S &S", "either &S &S"], "&I": ["part &S"], "&mI": ["field &mS"]}
USES = ["use_i I", "use_i I", "use_s &S", "use_s &S", "bump &mS", "bump &mS", "bump_i &mI", "take_s S", "take_d D", "take_r R", "take_w W", "take_n N"]
LIST_USES = ["use_l &E", "use_ss &&S", "bump_l &mE", "take_l E", "take_ll LL", "take_lm LM", "take_ln LN"]
NESTED_USES = ["take_j J", "bump_j &mJ", "take_g G", "take_j J", "take_h H", "bump_h &mH", "take_hm Hm"]
MORE_USES = USES + ["use_o O", "use_v V", "fill X", "take_o P", "take_q Q", "use_t T", "use_r &R", "bump_r &mR", "bump_w &mW"]

# The signatures: what Opoka and Rust write, the variables beyond the usual three, and the result.
SIGNATURES = [
    ("(p0: &S, p1: &mut S, p2: S)", "(p0: &S, p1: &mut S, p2: S)", [], None),
    ("(p0: &S, p1: &mut S, p2: S)", "(p0: &S, p1: &mut S, p2: S)", [], None),
    ("(p0: &S, p1: &mut S, p2: S) -> &S in p0", "<'a>(p0: &'a S, p1: &mut S, p2: S) -> &'a S", [], "&S"),
    ("(p0: &S, p1: &mut S, p2: S) -> &S in [p0, p1]", "<'a>(p0: &'a S, p1: &'a mut S, p2: S) -> &'a S", [], "&S"),
    ("(p0: &S, p1: &mut S, p2: S) -> &mut S in p1", "<'a>(p0: &S, p1: &'a mut S, p2: S) -> &'a mut S", [], "&mS"),
    ("(p0: &S, p1: &mut S, p2: S) -> R in p0", "<'a>(p0: &'a S, p1: &mut S, p2: S) -> R<'a>", [], "R"),
    ("(p0: &S, p1: &mut S, p2: S, p3: &mut R)", "(p0: &S, p1: &mut S, p2: S, p3: &mut R)", ["&mR"], None),
    ("(p0: &S, p1: &mut S, p2: S, p3: &mut R in p0)", "<'a>(p0: &'a S, p1: &mut S, p2: S, p3: &mut R<'a>)", ["&mR"], None),
    ("(p0: &S, p1: &mut S, p2: S, p3: &R) -> &S in *p3", "<'a>(p0: &S, p1: &mut S, p2: S, p3: &R<'a>) -> &'a S", ["&R"], "&S"),
    ("(p0: &S, p1: &mut S, p2: S, p3: &mut W) -> &mut S in p3", "<'a>(p0: &S, p1: &mut S, p2: S, p3: &'a mut W) -> &'a mut S", ["&mW"], "&mS"),
    ("(p0: &S, p1: &mut S, p2: S, p3: W) -> &mut S in p3", "<'a>(p0: &S, p1: &mut S, p2: S, p3: W<'a>) -> &'a mut S", ["W"], "&mS"),
    ("(p0: &S, p1: &mut S, p2: S, p3: R) -> &S in p3", "<'a>(p0: &S, p1: &mut S, p2: S, p3: R<'a>) -> &'a S", ["R"], "&S"),
]


class Var:
    def __init__(self, name, ty, mutable):
        self.name, self.ty, self.mutable = name, ty, mutable
        self.gone = False


class Gen:
    """One function. Expressions are pairs of texts, for Opoka and for Rust."""

    def __init__(self, rng, plain, nested=False):
        self.rng = rng
        self.plain = plain
        self.nested = nested
        self.scopes = [[]]
        self.count = 0
        self.out = []
        self.result = self.extra = None
        self.types = PLAIN if plain else {**PLAIN, **MORE, **LISTS, **(NESTED if nested else {})}
        more = [] if plain else [MORE_WAYS, LIST_WAYS] + ([NESTED_WAYS] if nested else [])
        self.ways = {t: PLAIN_WAYS.get(t, []) + [w for table in more for w in table.get(t, [])] for t in self.types}
        self.uses = USES if plain else MORE_USES + LIST_USES + (NESTED_USES * 3 if nested else [])
        self.stores = [] if plain else LIST_STORES + (NESTED_STORES * 2 if nested else [])

    # ---- expressions ----

    def some(self, ty, mutable=False):
        """A variable, usually one that still holds a value."""
        all_ = [v for s in self.scopes for v in s if v.ty == ty and (v.mutable or not mutable)]
        good = [v for v in all_ if not v.gone]
        if good and self.rng.random() < 0.97:
            return self.rng.choice(good)
        return self.rng.choice(all_) if all_ else None

    def way(self, text):
        source, form = text.split(" ", 1)
        v = self.some(source.rstrip("!"), source.endswith("!"))
        if v is None:
            return None
        both = form.split(" | ")
        return (both[0].replace("{}", v.name), both[-1].replace("{}", v.name))

    def move(self, ty):
        v = self.some(ty)
        if v is None:
            return None
        v.gone = True
        return (v.name, f"M({v.name}).0") if ty in EXCLUSIVE else (v.name, v.name)

    @staticmethod
    def argument(e, generic=False):
        """An exclusive borrow is lent to a function. Rust does that only where it knows that one is expected."""
        return (e[0], re.sub(r"^M\((\w+)\)\.0$", r"&mut *\1" if generic else r"\1", e[1]))

    @staticmethod
    def lent(e):
        """`J { out: x }` lends what `x` leads to in Rust, and moves `x` in Opoka."""
        return e

    def call(self, name, types, depth):
        parts = [self.expr(t, depth + 1) for t in types]
        if any(p is None for p in parts):
            return None
        parts = [self.argument(p) for p in parts]
        return tuple(f"{name}({', '.join(p[i] for p in parts)})" for i in (0, 1))

    def wrap(self, a, b, inner):
        return None if inner is None else (a.replace("{}", inner[0]), b.replace("{}", inner[1]))

    def new(self, ty, depth):
        """A value that is made here."""
        n = self.rng.randint(1, 9)
        if ty == "I":
            return (str(n), str(n))
        if ty == "S":
            return (f"S(a: {n}, b: 2)", f"S {{ a: {n}, b: 2 }}")
        if ty == "D":
            return (f"D(a: {n})", f"D {{ a: {n} }}")
        if ty in ("R", "N"):
            return self.wrap(f"{ty}(r: {{}})", f"{ty} {{ r: {{}} }}".replace("{ r", "{ r"), self.expr("&S", depth + 1))
        if ty == "W":
            return self.wrap("W(w: {})", "W { w: {} }", self.expr("&mS", depth + 1))
        if ty in ("O", "P", "Q"):
            if self.rng.random() < 0.2:
                return ("Option.none", "None")
            return self.wrap("Option.some({})", "Some({})", self.expr({"O": "&S", "P": "&mS", "Q": "S"}[ty], depth + 1))
        if ty in ("E", "LL", "LM", "LN"):
            if self.rng.random() < 0.2:
                return ("Vec.new()", "Vec::new()")
            e = self.expr({"E": "&S", "LL": "E", "LM": "&mS", "LN": "N"}[ty], depth + 1)
            return e and self.wrap("list({})", "list({})", self.argument(e, True))
        if ty == "OO":
            return self.wrap("Option.some({})", "Some({})", self.expr("&&S", depth + 1))
        if ty == "J":
            return self.wrap("J(out: {})", "J { out: {} }", self.lent(self.expr("&mR", depth + 1)))
        if ty in ("H", "Hm"):
            p = ("Option.none", "None") if self.rng.random() < 0.5 else self.expr({"H": "O", "Hm": "P"}[ty], depth + 1)
            s = self.expr("S", depth + 1)
            return p and s and (f"{ty}(p: {p[0]}, s: {s[0]})", f"{ty} {{ p: {p[1]}, s: {s[1]} }}")
        if ty == "G":
            return self.wrap("G(list: {})", "G { list: {} }", self.lent(self.expr("&mE", depth + 1)))
        if ty == "TL":
            a, b = self.expr("&S", depth + 1), self.expr("E", depth + 1)
            return a and b and (f"({a[0]}, {b[0]})", f"({a[1]}, {b[1]})")
        if ty == "A":
            a, b = self.expr("S", depth + 1), self.expr("S", depth + 1)
            return (f"[{a[0]}, {b[0]}]", f"[{a[1]}, {b[1]}]")
        if ty == "T":
            a, b = self.expr("&S", depth + 1), self.expr("I", depth + 1)
            return a and b and (f"({a[0]}, {b[0]})", f"({a[1]}, {b[1]})")
        return None

    def expr(self, ty, depth=0):
        r = self.rng
        options = [lambda w=w: self.way(w) for w in self.ways[ty]]
        if ty in MOVES:
            options += [lambda: self.move(ty)] * 2
        options += [lambda: self.new(ty, depth)] * (4 if ty in ("S", "D", "R", "N", "W", "A", "O", "P", "Q", "T", "E", "LL", "LM", "LN", "TL", "J", "G", "H", "Hm") else 1)
        if depth < 2:
            options += [lambda c=c: self.call(c.split()[0], c.split()[1:], depth) for c in PLAIN_CALLS.get(ty, [])]
            if ty == "&S" and not self.plain:
                options += [lambda: self.choice(depth), lambda: self.otherwise(depth)]
        while options:
            e = options.pop(r.randrange(len(options)))()
            if e is not None:
                return e
        return None

    def choice(self, depth):
        a, b = self.expr("&S", depth + 1), self.expr("&S", depth + 1)
        return a and b and (f"(c() ? {a[0]} : {b[0]})", f"(if c() {{ {a[1]} }} else {{ {b[1]} }})")

    def otherwise(self, depth):
        a, b = self.expr("O", depth + 1), self.expr("&S", depth + 1)
        if not (a and b) or a[0] == "Option.none":
            return None
        return (f"({a[0]} orelse {b[0]})", f"(match {a[1]} {{ Some(x) => x, None => {b[1]} }})")

    # ---- statements ----

    def line(self, indent, *text):
        self.out.append(("    " * indent + text[0], "    " * indent + text[-1]))

    def declare(self, ty, mutable):
        name = f"v{self.count}"
        self.count += 1
        v = Var(name, ty, mutable)
        self.scopes[-1].append(v)
        return v

    def let(self, indent):
        r = self.rng
        kinds = ["I", "S", "S", "D", "&S", "&S", "&mS", "&mS", "&I", "&mI", "R", "R", "W", "N"]
        x = r.random()
        if not self.plain and self.nested and x < 0.35:
            ty = r.choice(["J", "J", "J", "&mJ", "&m&mR", "G", "&mR", "&mR", "R", "H", "H", "&mH", "Hm", "&mHm"])
        elif not self.plain and x < 0.6:
            ty = r.choice(["E", "E", "E"] + list(LISTS))
        else:
            ty = r.choice(kinds if self.plain or r.random() < 0.5 else list(MORE) + ["K", "K"])
        mutable = r.random() < 0.6
        if ty == "K":
            return self.closure(indent)
        a, b = self.types[ty]
        if r.random() < 0.06:
            v = self.declare(ty, True)
            v.gone = True
            return self.line(indent, f"var {v.name}: {a};", f"let mut {v.name}: {b};")
        e = self.expr(ty)
        if e is None:
            return
        v = self.declare(ty, mutable)
        self.line(indent, f"{'var' if mutable else 'let'} {v.name}: {a} = {e[0]};", f"let {'mut ' if mutable else ''}{v.name}: {b} = {e[1]};")

    def closure(self, indent):
        """A closure that reads what it has captured (`K`), or changes it (`L`)."""
        kind, ty, capture, use = self.rng.choice([
            ("K", "S", "&", "read"), ("K", "&S", "", "read"), ("K", "S", "", "read"), ("K", "R", "&", "deep"), ("L", "S", "&mut ", "write"), ("L", "&mS", "", "write"),
            ("L", "W", "&mut ", "far"),
            # A borrow that is captured lends what it leads to (SYN-37).
            ("K", "&S", "&*", "read"), ("K", "&mS", "&*", "read"), ("L", "&mS", "&mut *", "write"), ("L", "&mS", "&mut *", "write"),
        ])
        v = self.some(ty, capture == "&mut ")
        if v is None:
            return
        n = v.name
        body = {
            "read": ("-> u32 { return {}.a; }", "{}.a"), "deep": ("-> u32 { return {}.r.a; }", "{}.r.a"), "write": ("{ {}.a = 1; }", "{ {}.a = 1; }"),
            "far": ("{ {}.w.a = 1; }", "{ {}.w.a = 1; }"),
        }[use]
        taken = f"M({n}).0" if ty in EXCLUSIVE and not capture.endswith("*") else f"{capture}{n}"
        if capture == "" and ty in MOVES:
            v.gone = True
            if ty == "S":
                # Rust would capture the field alone.
                body = (body[0], "{ let {n} = &{n}; {n}.a }".replace("{n}", "{}"))
        k = self.declare(kind, kind == "L" or self.rng.random() < 0.5)
        word, mut = ("var", "mut ") if k.mutable else ("let", "")
        self.line(indent, f"{word} {k.name} = fn [{capture.rstrip('*')}{n}] () {body[0].replace('{}', n)};", f"let {mut}{k.name} = {{ let {n} = {taken}; move || {body[1].replace('{}', n)} }};")

    def assign(self, indent, place, ty, again=None):
        """An assignment to a part. `again` is how Rust can write it for the whole."""
        e = self.expr(ty)
        if e is None or place is None:
            return
        tail = f" //@ {again.replace('{}', e[1])};" if again else ""
        self.line(indent, f"{place} = {e[0]};", f"{place} = {e[1]};{tail}")

    def make(self, indent, ty):
        """A new variable of a type, after another one that it can be made of if necessary."""
        e = self.expr(ty)
        if e is None and ty in NEEDS and self.make(indent, NEEDS[ty]):
            e = self.expr(ty)
        if e is None:
            return None
        v = self.declare(ty, True)
        a, b = self.types[ty]
        self.line(indent, f"var {v.name}: {a} = {e[0]};", f"let mut {v.name}: {b} = {e[1]};")
        return v

    def keep(self, indent):
        """A statement that stores something."""
        source, form = self.rng.choice(self.stores).split(" ", 1)
        form, mark, again = (re.split(r" ([@#]) ", form, maxsplit=1) + ["", ""])[:3]
        v = self.some(source.rstrip("!"), source.endswith("!")) or self.make(indent, source.rstrip("!"))
        parts = [self.expr(t, 1) for t in re.findall(r"<([^>]+)>", form.split(" | ")[0])]
        if v is None or any(p is None for p in parts):
            return
        lent = [self.argument(p, True) for p in parts]
        parts = [self.argument(p) for p in parts]
        both = form.split(" | ")
        out = []
        for text, i in ((both[0], 0), (both[-1], 1)):
            rest = iter(parts)
            out.append(re.sub(r"<[^>]+>", lambda _: next(rest)[i], text).replace("{}", v.name))
        if again:
            out[1] += f" //{mark} " + re.sub(r"<[^>]+>", lambda _: lent[0][1], again).replace("{}", v.name)
        elif re.match(r"\{\}\S*\.\w+\(|\w+\(\{\}", both[-1]) and len(parts) == 1:
            out[1] += f" //@ let t = {lent[0][1]}; " + re.sub(r"<[^>]+>", "t", both[-1]).replace("{}", v.name)
        self.line(indent, *out)

    def simple(self, indent):
        r = self.rng
        if self.stores and r.random() < (0.4 if self.nested else 0.25):
            return self.keep(indent)
        places = [("S!", "a", "I"), ("&mS", "a", "I"), ("&mI", "*", "I"), ("R!", "r", "&S"), ("W!", "w.a", "I")]
        if not self.plain:
            places += [("A!", "[0].a", "I"), ("A!", "[1]", "S"), ("X", "[0].b", "I"), ("X", "[1]", "S"), ("&mR", "r", "&S"), ("&mW", "w.b", "I"), ("T!", "0", "&S"), ("&mW", "w", "&mS")]
        x = r.random()
        if x < 0.2:
            v = self.some(r.choice(list(self.types)), True)
            e = v and self.expr(v.ty)
            if e:
                self.line(indent, f"{v.name} = {e[0]};", f"{v.name} = {e[1]};")
                v.gone = False
        elif x < 0.42:
            source, field, ty = r.choice(places)
            v = self.some(source.rstrip("!"), source.endswith("!"))
            if v:
                place = f"*{v.name}" if field == "*" else v.name + ("" if field[0] == "[" else ".") + field
                self.assign(indent, place, ty, {"R": f"{v.name} = R {{ r: {{}} }}", "T": f"{v.name} = ({{}}, 0)"}.get(v.ty))
        elif x < 0.48:
            v = self.some("R", True)
            e = self.expr("&S", 1)
            if v and e:
                self.line(indent, f"store(&mut {v.name}, {e[0]});", f"store(&mut {v.name}, {e[1]}); //@ {v.name} = R {{ r: {e[1]} }};")
        elif x < 0.58 and not self.plain:
            v = self.some("K") if r.random() < 0.5 else self.some("L")
            if v:
                self.line(indent, f"use_i({v.name}());" if v.ty == "K" else f"{v.name}();")
        elif x < 0.64 and not self.plain:
            v = self.some("S", True) if r.random() < 0.5 else self.some("&mS")
            e = self.expr("I")
            if v and e:
                self.line(indent, f"{v.name}.set({e[0]});", f"{v.name}.set({e[1]}); //@ let t = {e[1]}; {v.name}.set(t);")
        else:
            name, ty = r.choice(self.uses).split()
            e = self.move(ty) if name.startswith("take") and r.random() < 0.8 else self.expr(ty)
            if e is not None:
                e = self.argument(e)
                self.line(indent, f"{name}({e[0]});", f"{name}({e[1]});")

    def block(self, indent, size, loops, bound=None):
        """The body of a statement. `bound` is the type of a variable that a pattern made."""
        self.scopes.append([] if bound is None else [bound])
        for _ in range(size):
            self.statement(indent, loops)
        self.scopes.pop()

    def match(self, indent, loops):
        source, form, inner = self.rng.choice([("O", "{}", "&S"), ("P", "{}", "&mS"), ("P!", "&mut {}", None), ("Q", "&{}", "&S"), ("Q!", "&mut {}", "&mS"), ("Q", "{}", "S")])
        v = self.some(source.rstrip("!"), source.endswith("!"))
        if v is None:
            return
        x = Var(f"v{self.count}", inner, False)
        self.count += 1
        text = form.replace("{}", v.name)
        self.line(indent, f"match {text} {{")
        name = x.name if inner else "_"
        self.line(indent + 1, f"Option.some({name}) => {{", f"Some({name}) => {{")
        self.block(indent + 2, self.rng.randint(1, 3), loops, x)
        self.line(indent + 1, "}")
        self.line(indent + 1, "Option.none => {", "None => {")
        self.block(indent + 2, self.rng.randint(0, 2), loops)
        self.line(indent + 1, "}")
        self.line(indent, "}")
        if form == "{}" and inner != "&S":
            v.gone = True

    def loop(self, indent, loops):
        x = self.rng.random()
        if self.plain or x < 0.4:
            self.line(indent, "while c() {")
            self.block(indent + 1, self.rng.randint(1, 4), loops + 1)
            return self.line(indent, "}")
        ty = "V" if x < 0.6 else "X" if x < 0.8 else "VL"
        e = self.expr(ty)
        if e is None:
            return
        item = Var(f"v{self.count}", {"V": "&S", "X": "&mS", "VL": "&&S"}[ty], False)
        self.count += 1
        self.line(indent, f"for {item.name} in {e[0]} {{", f"for {item.name} in {e[1]} {{")
        self.block(indent + 1, self.rng.randint(1, 4), loops + 1, item)
        self.line(indent, "}")

    def leave(self, indent, last=False):
        if self.result is None:
            return None if last else self.line(indent, "if c() { return; }")
        e = self.expr(self.result)
        if e is None:
            return self.line(indent, "loop {}")
        head, tail = ("", "") if last else ("if c() { ", " }")
        self.line(indent, f"{head}return {e[0]};{tail}", f"{head}return {e[1]};{tail}")

    def statement(self, indent, loops):
        r = self.rng
        x = r.random()
        if indent > 4 or x < 0.36:
            self.let(indent)
        elif x < 0.84:
            self.simple(indent)
        elif x < 0.88:
            self.line(indent, "if c() {")
            self.block(indent + 1, r.randint(1, 3), loops)
            if r.random() < 0.5:
                self.line(indent, "} else {")
                self.block(indent + 1, r.randint(1, 3), loops)
            self.line(indent, "}")
        elif x < 0.92:
            self.loop(indent, loops)
        elif x < 0.95 and not self.plain:
            self.match(indent, loops)
        elif x < 0.97:
            self.line(indent, "{")
            self.block(indent + 1, r.randint(1, 4), loops)
            self.line(indent, "}")
        elif loops:
            self.line(indent, f"if c() {{ {r.choice(['break', 'continue'])}; }}")
        else:
            self.leave(indent)

    def function(self, name, size):
        a, b, more, self.result = SIGNATURES[0] if self.plain else self.rng.choice(SIGNATURES)
        self.extra = more[0] if more else None
        self.scopes[0] = [Var("p0", "&S", False), Var("p1", "&mS", False), Var("p2", "S", False)] + [Var("p3", t, False) for t in more]
        for _ in range(size):
            self.statement(1, 0)
        self.leave(1, last=True)
        effects = " effects [alloc, trap]"
        a = a.replace(") ->", f"){effects} ->") if "->" in a else a + effects
        return f"fn {name}{a} {{\n" + "\n".join(x[0] for x in self.out) + "\n}\n", f"fn {name}{b} {{\n" + "\n".join(x[1] for x in self.out) + "\n}\n"


def verdicts(texts, prelude, run):
    """The names of the functions that a checker refuses, with what it says."""
    whole = prelude
    starts = []
    for name, text in texts:
        starts.append((whole.count("\n") + 1, name))
        whole += text + "\n"
    out = {}
    for line, message in run(whole):
        first, name = max((s for s in starts if s[0] <= line), default=(1, "prelude"))
        out.setdefault(name, []).append(f"{line - first + 1}: {message}")
    return out


def second(text, problems):
    """The second form of a function that Rust refuses. For Rust, a new value for a part is a use of the whole variable,
    so what the part gets is looked at by itself, unless Rust complains about exactly this assignment."""
    # A `let`, an assignment and a field lend an exclusive borrow in Opoka, and `M(x).0` makes Rust move it (MEM-15).
    for x in {m[1] for e in problems if (m := re.search(r"E0382 .* of moved value: `(\w+)`", e))}:
        text = re.sub(r"(= |\{ (?:w|out): )M\(%s\)\.0(;| \})" % x, r"\1&mut *%s\2" % x, text)
    lines = text.split("\n")
    about = {int(p.split(": ", 1)[0]) - 1 for p in problems if re.match(r"\d+: E0506 cannot assign", p)}
    for i, x in enumerate(lines):
        m = re.match(r"( *)[^;]*; //([@#]) (.*)", x)
        if m and (m.group(2) == "@" or i not in about):
            lines[i] = m.group(1) + m.group(3)
    return "\n".join(lines)


def after(lines, at):
    """The lines that can run after line `at`: those that follow, without other branches."""
    depth = len(lines[at]) - len(lines[at].lstrip())
    other = None
    for x in lines[at + 1:]:
        here = len(x) - len(x.lstrip())
        if other is not None:
            if here > other or not x.lstrip().startswith("}"):
                continue
            other = None
            if "else" not in x:
                continue
        if here < depth:
            depth = here
            if x.lstrip().startswith("} else"):
                other = here
                continue
        elif here == depth and x.lstrip() == "None => {":
            other = here
            continue
        yield x


def looks_at(line, own, names):
    """Whether a line looks at what one of these variables holds. The part `s` of the variable that borrows from itself
    is what is borrowed, and says nothing about the borrow, although Rust counts it as a use of the whole variable.
    A new value for all of it looks at nothing either."""
    return re.search(rf"\b({names})\b", re.sub(rf"\b{own}\.s\b|^ *{own} = ", "", line))


def unused(text, problems):
    """Whether all problems are of the last but one kind: nothing that can run later looks at the variable that
    gets a value that borrows from it, or at anything that the value was made of, also if a loop comes back to it."""
    lines = text.split("\n")
    for p in problems:
        at, message = p.split(": ", 1)
        at = int(at) - 1
        m = re.match(r"( +)(\*?)(v\d+)((?:\.\w+)*) = ", lines[at])
        if not (m and message.startswith(f"E0506 cannot assign to `{m.group(2)}{m.group(3)}{m.group(4)}`")):
            return False
        # A number or a struct of its own holds nothing of what it is made of.
        names = m.group(3) if m.group(4).startswith(".s") else "|".join(set(re.findall(r"\bv\d+\b", lines[at])))
        if any(looks_at(x, m.group(3), names) for x in after(lines, at)):
            return False
        depth = len(m.group(1))
        for k in reversed(range(at)):
            x = lines[k]
            if re.match(rf" +let (mut )?{m.group(3)}\b", x):
                break  # Each round of a loop around the declaration has a new variable.
            here = len(x) - len(x.lstrip())
            if here < depth:
                depth = here
                if x.lstrip().startswith(("while", "for")) and any(looks_at(y, m.group(3), names) for y in lines[k:at]):
                    return False
    return True


# What the generator must not produce: mistakes that have nothing to do with ownership.
OWNERSHIP = {"E0381", "E0382", "E0499", "E0502", "E0503", "E0505", "E0506", "E0507", "E0508", "E0509", "E0510", "E0515", "E0521", "E0597", "E0621", "E0713", "E0716", ""}
RULES = {"MEM-1", "MEM-3", "MEM-5", "MEM-11", "MEM-12", "MEM-13", "MEM-19", "MEM-24", "MEM-25"}


def checker(kind, opc, directory, polonius=None):
    """A function from a text to the lines of what is wrong with it, by Opoka (`ax`) or Rust (`rs`)."""
    path = os.path.join(directory, f"check.{kind}")

    def rust(text):
        open(path, "w").write(text)
        flags, env = ([f"-Zpolonius={polonius}"], {"RUSTC_BOOTSTRAP": "1"}) if polonius else ([], {})
        r = subprocess.run(["rustc", *flags, "--edition=2021", "--crate-type=lib", "--emit=metadata", "--error-format=json", "-o", path + ".rmeta", path], capture_output=True, text=True, env={**os.environ, **env})
        for line in r.stderr.splitlines():
            m = json.loads(line)
            if m["level"] == "error" and m["spans"]:
                code = (m["code"] or {}).get("code", "")
                assert code in OWNERSHIP, m["rendered"]
                primary = next(s for s in m["spans"] if s["is_primary"])
                yield primary["line_start"], f"{code} {m['message']}"

    def opoka(text):
        open(path, "w").write(text)
        r = subprocess.run([opc, "check", "--text", path], capture_output=True, text=True, env={**os.environ, "OPC_CACHE": "off"})
        assert "problem" in r.stdout, r.stdout + r.stderr
        for m in re.finditer(r"^\S*?check\.op:(\d+):\d+:? error (\S+): (.*)$", r.stdout, re.M):
            assert m.group(2) in RULES, r.stdout[m.start(): m.start() + 600]
            yield int(m.group(1)), f"{m.group(2)} {m.group(3)}"

    return opoka if kind == "op" else rust


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--opc", required=True)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--count", type=int, default=200, help="functions in a round")
    p.add_argument("--rounds", type=int, default=5)
    p.add_argument("--show", type=int, default=3, help="how many differences to print")
    p.add_argument("--plain", action="store_true")
    p.add_argument("--nested", action="store_true")
    p.add_argument("--all", action="store_true", help="with --nested, print also what Opoka alone refuses")
    args = p.parse_args()
    known = "Rust stricter in a known way"
    tied = "Rust may tie two variables"
    total = {"both accept": 0, "both refuse": 0, "only Opoka refuses": 0, "only Rust refuses": 0, known: 0, tied: 0}
    shown = 0
    prelude = (Opoka + NESTED_OPOKA, RUST + NESTED_RUST) if args.nested else (Opoka, RUST)
    with tempfile.TemporaryDirectory() as d:
        opoka = checker("op", args.opc, d)
        rust = checker("rs", None, d)

        for k in range(args.rounds):
            rng = random.Random(args.seed * 1000 + k)
            pairs = [(f"f{i}", *Gen(rng, args.plain, args.nested).function(f"f{i}", rng.choice([3, 4, 5, 6, 7, 8, 10, 14]))) for i in range(args.count)]
            a = verdicts([(n, x) for n, x, _ in pairs], prelude[0], opoka)
            b = verdicts([(n, y) for n, _, y in pairs], prelude[1], rust)
            assert "prelude" not in a and "prelude" not in b, (a.get("prelude"), b.get("prelude"))
            again = {n: second(y, b[n]) for n, _, y in pairs if n in b and n not in a}
            # Each of the two forms of Rust's coming checker is stricter than the other somewhere. Both
            # find every real error, so only what both of them say counts.
            still = {n: None for n in again}
            for kind in ["next", "legacy"]:
                if still:
                    found = verdicts([(n, again[n]) for n in still], prelude[1], checker("rs", None, d, kind))
                    found = {n: set(found.get(n, [])) & (still[n] or set(found.get(n, []))) for n in still}
                    still = {n: v for n, v in found.items() if v and not unused(again[n], v)}
            for name, x, y in pairs:
                key = {(False, False): "both accept", (True, True): "both refuse", (True, False): "only Opoka refuses", (False, True): "only Rust refuses"}[(name in a, name in b)]
                if key == "only Rust refuses" and name not in still:
                    key = known
                elif key == "only Rust refuses" and all(re.match(r"\d+: (E0621|E0521| )", m) for m in still[name]):
                    key = tied
                total[key] += 1
                if (key.startswith("only") or key == tied) and shown < args.show and not (args.nested and not args.all and key == "only Opoka refuses"):
                    shown += 1
                    print(f"---- {key} (seed {args.seed}, round {k}):\n{x}")
                    print("\n".join(a.get(name, []) + b.get(name, []) + ["then " + s for s in sorted(still.get(name, []))]), "\n")
    print(", ".join(f"{k}: {v}" for k, v in total.items()))
    many = total[tied] * 2000 > sum(total.values())
    stricter = total["only Opoka refuses"] * 2000 > sum(total.values()) and not args.nested
    return 1 if total["only Rust refuses"] or many or stricter else 0


if __name__ == "__main__":
    raise SystemExit(main())
