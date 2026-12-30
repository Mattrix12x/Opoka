#!/usr/bin/env python3
"""Writes random programs in Opoka and in Rust, and compares what they do.

    programs.py [--opc PATH] [--seed N] [--count N] [--functions N] [--keep DIR] [--ways WAY,...]

`behaviour.py` asks where borrows and destructors go. This asks about everything else at once: numbers of every width,
conversions, texts, tuples, arrays, structs, enums with their patterns, options, lists, boxes, generic functions, traits
and trait objects, closures, iterators, failures, loops with labels, and early ways out. Every program is made with its
types, so both compilers have to accept it. Its functions mix everything they see into a checksum.

Each case runs in Opoka's interpreter, as machine code, and optimised by Cranelift and by LLVM. It has to end as in
Rust, with the same checksum or with a trap where Rust panics. The exit code is 1 if there is a difference.
"""
import argparse
import json
import os
import random
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
INTS = ["i8", "i16", "i32", "i64", "i128", "u8", "u16", "u32", "u64", "u128"]
COMMON = ["i32", "u32", "i64", "u64", "u8"]
RUST = {"str": "String", "char": "char", "bool": "bool", "f64": "f64"}


def bits(t):
    return int(t[1:])


def low(t):
    return -(1 << (bits(t) - 1)) if t[0] == "i" else 0


def high(t):
    return (1 << (bits(t) - (t[0] == "i"))) - 1


class Types:
    """Types are tuples: ("i32",), ("str",), ("tuple", a, b), ("array", t, n), ("struct", k), ("enum", k), ("option", t),
    ("vec", t), ("box", t)."""

    def __init__(self, r):
        self.r, self.structs, self.enums, self.known = r, [], [], {}

    def simple(self):
        r = self.r
        return (r.choice(COMMON if r.random() < 0.7 else INTS),) if r.random() < 0.72 else (r.choice(["bool", "char", "f64", "str"]),)

    def any(self, depth=2):
        r, x = self.r, self.r.random()
        if depth == 0 or x < 0.45:
            return self.simple()
        if x < 0.6 and self.structs:
            return ("struct", r.randrange(len(self.structs)))
        if x < 0.72 and self.enums:
            return ("enum", r.randrange(len(self.enums)))
        if x < 0.8:
            return ("tuple", *[self.any(depth - 1) for _ in range(r.randint(2, 3))])
        if x < 0.86:
            return ("array", self.any(depth - 1), r.randint(1, 4))
        if x < 0.92:
            return ("option", self.any(depth - 1))
        if x < 0.98:
            return ("vec", self.any(depth - 1))
        return ("box", self.any(depth - 1))

    def copies(self, t):
        k = t[0]
        if k in ("str", "vec", "box", "struct", "enum"):
            return False
        return all(self.copies(x) for x in t[1:] if isinstance(x, tuple))

    def ax(self, t):
        k = t[0]
        if k == "str":
            return "String"
        if k == "tuple":
            return "(" + ", ".join(map(self.op, t[1:])) + ")"
        if k == "array":
            return f"[{self.op(t[1])}; {t[2]}]"
        if k in ("struct", "enum"):
            return ("S" if k == "struct" else "E") + str(t[1])
        if k in ("option", "vec", "box"):
            return f"{k.capitalize()}[{self.op(t[1])}]"
        return k

    def rs(self, t):
        return re.sub(r"\b(Option|Vec|Box)\[", r"\1<", self.op(t)) if not any(w in str(t) for w in ("option", "vec", "box")) else self.rust(t)

    def rust(self, t):
        k = t[0]
        if k == "tuple":
            return "(" + ", ".join(map(self.rust, t[1:])) + ")"
        if k == "array":
            return f"[{self.rust(t[1])}; {t[2]}]"
        if k in ("option", "vec", "box"):
            return f"{k.capitalize()}<{self.rust(t[1])}>"
        return self.op(t)

    def number(self, t):
        """The number of the function that mixes values of a type into the checksum."""
        if t not in self.known:
            for x in t[1:]:
                if isinstance(x, tuple):
                    self.number(x)
            self.known[t] = len(self.known)
        return self.known[t]

    def mixers(self):
        """These functions, in both languages."""
        for k, fields in enumerate(self.structs):
            self.number(("struct", k))
        for k in range(len(self.enums)):
            self.number(("enum", k))
        a, b, done = [], [], set()
        while len(done) < len(self.known):
            for t, n in list(self.known.items()):
                if n in done:
                    continue
                done.add(n)
                m = lambda x, place: (f"m{self.number(x)}({place}, h);",) * 2
                k = t[0]
                if k in INTS:
                    s = (f"h.add(u64.truncate(*x)); h.add(u64.truncate(*x >> {bits(t[0]) - 1}));",
                         f"h.add(*x as u64); h.add((*x >> {bits(t[0]) - 1}) as u64);")
                elif k == "bool":
                    s = ("h.add(*x ? 1 : 2);", "h.add(if *x { 1 } else { 2 });")
                elif k == "char":
                    s = ("h.add(u64.from(u32.from(*x)));", "h.add(*x as u64);")
                elif k == "f64":
                    s = ("h.add(x.is_nan() ? 77 : x.to_bits());", "h.add(if x.is_nan() { 77 } else { x.to_bits() });")
                elif k == "str":
                    s = ("for c in x.chars() { h.add(u64.from(u32.from(c))); } h.add(5);", "for c in x.chars() { h.add(c as u64); } h.add(5);")
                elif k == "tuple":
                    s = tuple(" ".join(p) for p in zip(*[m(e, f"&x.{i}") for i, e in enumerate(t[1:])]))
                elif k in ("array", "vec"):
                    ends = ("h.add(u64.truncate(x.len()));", "h.add(x.len() as u64);")
                    s = tuple(f"for e in {it} {{ {m(t[1], 'e')[0]} }} {end}" for it, end in zip(("x", "x"), ends))
                elif k == "option":
                    s = (f"match x {{ Option.some(e) => {{ {m(t[1], 'e')[0]} }} Option.none => {{ h.add(9); }} }}", f"match x {{ Some(e) => {{ {m(t[1], 'e')[0]} }} None => {{ h.add(9); }} }}")
                elif k == "box":
                    s = (m(t[1], "&**x")[0], m(t[1], "&**x")[0])
                elif k == "struct":
                    s = (" ".join(m(e, f"&x.a{i}")[0] for i, e in enumerate(self.structs[t[1]])),) * 2
                else:
                    arms = [[], []]
                    for i, parts in enumerate(self.enums[t[1]]):
                        names = [f"p{j}" for j in range(len(parts))]
                        body = f"h.add({i}); " + " ".join(m(e, n)[0] for n, e in zip(names, parts))
                        of = f"({', '.join(names)})" if parts else ""
                        arms[0].append(f"E{t[1]}.v{i}{of} => {{ {body} }}")
                        arms[1].append(f"E{t[1]}::V{i}{of} => {{ {body} }}")
                    s = tuple(f"match x {{ {' '.join(x)} }}" for x in arms)
                a.append(f"fn m{n}(x: &{self.op(t)}, h: &mut H) effects [trap] {{ {s[0]} }}")
                b.append(f"fn m{n}(x: &{self.rust(t)}, h: &mut H) {{ {s[1]} }}")
        return a, b


OPOKA_HEAD = """use std.io;

struct H {
    s: u64,
}

impl H {
    fn add(&mut self, n: u64) effects [] {
        self.s = (self.s ^ n).wrapping_mul(1099511628211).rotate_left(5);
    }
}

enum Bad {
    small(u32),
    other,
}

/// Each function takes from this. When nothing is left, loops end and calls give back at once.
struct Fuel {
    left: u32,
}

impl Fuel {
    fn more(&mut self) effects [] -> bool {
        if self.left == 0 {
            return false;
        }
        self.left = self.left.wrapping_sub(1);
        return true;
    }
}

trait Look {
    fn look(&self, n: u32) -> u64;
    fn twice(&self, n: u32) -> u64 {
        return self.look(n).wrapping_mul(2).wrapping_add(self.look(n ^ 1));
    }
}

fn either[T: Clone](first: bool, a: &T, b: &T) effects [alloc, trap] -> T {
    return first ? a.clone() : b.clone();
}

/// The compiler does not calculate with what comes out of it.
@inline(never)
fn hide[T: Copy](x: T) effects [] -> T {
    return x;
}

fn applied[T, U, F: Fn(T) effects [alloc, trap] -> U](f: F, x: T) effects [alloc, trap] -> U {
    return f(x);
}

fn count_if[T, F: FnMut(&T) effects [alloc, trap] -> bool](all: Span[T], f: &mut F) effects [alloc, trap] -> u32 {
    var n: u32 = 0;
    for x in all {
        if f(x) {
            n += 1;
        }
    }
    return n;
}

fn behind(x: &dyn Look, n: u32) -> u64 {
    return x.twice(n);
}

/// These give back what they get, as one result among others. The compiler does not see that it is the same.
@inline(never)
fn lent[T](x: &mut T, n: u32) fails u32 effects [] -> &mut T in x {
    if n > 3_000_000_000 {
        fail n;
    }
    return x;
}

@inline(never)
fn numbered[T](x: &mut T, n: u32) effects [] -> (u32, &mut T) in x {
    return (n ^ 5, x);
}

@inline(never)
fn put[T: Clone](x: &mut T, y: &T) effects [alloc, trap] {
    *x = y.clone();
}

"""

RUST_HEAD = """#![allow(warnings, arithmetic_overflow, unconditional_panic, unconditional_recursion)]
struct H { s: u64 }
impl H { fn add(&mut self, n: u64) { self.s = (self.s ^ n).wrapping_mul(1099511628211).rotate_left(5); } }
enum Bad { Small(u32), Other }
struct Fuel { left: u32 }
impl Fuel { fn more(&mut self) -> bool { if self.left == 0 { return false; } self.left -= 1; true } }
trait Look { fn look(&self, n: u32) -> u64; fn twice(&self, n: u32) -> u64 { self.look(n).wrapping_mul(2).wrapping_add(self.look(n ^ 1)) } }
fn either<T: Clone>(first: bool, a: &T, b: &T) -> T { if first { a.clone() } else { b.clone() } }
#[inline(never)] fn hide<T: Copy>(x: T) -> T { x }
fn applied<T, U, F: Fn(T) -> U>(f: F, x: T) -> U { f(x) }
fn count_if<T, F: FnMut(&T) -> bool>(all: &[T], f: &mut F) -> u32 { let mut n = 0u32; for x in all { if f(x) { n += 1; } } n }
fn behind(x: &dyn Look, n: u32) -> u64 { x.twice(n) }
#[inline(never)] fn lent<T>(x: &mut T, n: u32) -> Result<&mut T, u32> { if n > 3_000_000_000 { Err(n) } else { Ok(x) } }
#[inline(never)] fn numbered<T>(x: &mut T, n: u32) -> (u32, &mut T) { (n ^ 5, x) }
#[inline(never)] fn put<T: Clone>(x: &mut T, y: &T) { *x = y.clone(); }
macro_rules! sat { ($t:ty, $x:expr) => {{ let x = $x; <$t>::try_from(x).unwrap_or(if x > 0 { <$t>::MAX } else { <$t>::MIN }) }} }
"""


class Function:
    def __init__(self, g, k):
        self.g, self.k, self.r, self.t = g, k, g.r, g.types
        r = self.r
        self.params = [(f"x{i}", self.t.any(), r.choice(["value", "value", "ref", "mut"])) for i in range(r.randint(0, 3))]
        self.result = self.t.any()
        self.fails = r.random() < 0.3
        self.names = len(self.params)
        self.loops = []

    # ---- names ----

    def fresh(self):
        self.names += 1
        return f"x{self.names}"

    def reads(self, env, t):
        return [v for v in env if v["type"] == t]

    # ---- expressions: each is the pair of its texts ----

    def read(self, v):
        """The value of a variable. What cannot be copied is cloned."""
        stars = {"value": 0, "ref2": 2}.get(v["how"], 1)
        if self.t.copies(v["type"]):
            return (f"({'*' * stars}{v['name']})" if stars else v["name"],) * 2
        if stars == 2:
            return (f"(**{v['name']}).clone()",) * 2
        return (f"{v['name']}.clone()",) * 2

    def literal(self, t):
        r, k = self.r, t[0]
        if k in INTS:
            pick = r.random()
            if pick < 0.05:
                w = r.choice(["MIN", "MAX"])
                return f"{k}.{w}", f"{k}::{w}"
            n = r.randint(0, 9) if pick < 0.6 else r.randint(0, min(high(k), 300)) if pick < 0.8 else r.randint(0, high(k))
            return (f"(-{n}_{k})" if low(k) < 0 and r.random() < 0.3 else f"{n}_{k}",) * 2
        if k == "bool":
            return (r.choice(["true", "false"]),) * 2
        if k == "char":
            return (repr(r.choice("abcxyz09 é🦀")),) * 2
        if k == "f64":
            x = r.choice(["0.0", "1.0", "0.5", "2.25", "1.0e300", "3.0", "1.0e-300", "100.125"])
            x += "_f64"
            return (f"(-{x})" if r.random() < 0.3 else x,) * 2
        s = "".join(r.choice("ab cdé1🦀,") for _ in range(r.randint(0, 6)))
        return (f'String.from("{s}")', f'String::from("{s}")')

    def value(self, env, t, depth):
        """An expression of a type."""
        r, k = self.r, t[0]
        same = self.reads(env, t)
        if same and r.random() < (0.45 if depth else 0.9):
            return self.read(r.choice(same))
        parts = [w for w in (self.part(env, t) for _ in range(3)) if w]
        if parts and r.random() < 0.3:
            return parts[0]
        if depth <= 0 and k in RUST or depth <= 0 and k in INTS:
            return self.literal(t)
        d = depth - 1
        if depth > 0 and r.random() < 0.12:
            c, x, y = self.value(env, ("bool",), d), self.value(env, t, d), self.value(env, t, d)
            return f"({c[0]} ? {x[0]} : {y[0]})", f"(if {c[1]} {{ {x[1]} }} else {{ {y[1]} }})"
        if depth > 0 and r.random() < 0.06:
            c, x, y = self.value(env, ("bool",), d), self.value(env, t, d), self.value(env, t, d)
            return f"either({c[0]}, &{x[0]}, &{y[0]})", f"either({c[1]}, &{x[1]}, &{y[1]})"
        if depth > 0 and r.random() < 0.18:
            c = self.call(env, t, d)
            if c:
                return c
        if depth > 0 and r.random() < 0.08:
            c = self.applied(env, t, d)
            if c:
                return c
        if k in INTS:
            return self.integer(env, t, d)
        if k == "bool":
            return self.truth(env, d)
        if k == "f64":
            return self.float(env, d)
        if k == "char":
            if depth > 0 and r.random() < 0.4:
                x = self.value(env, ("u8",), d)
                return f"char.from({x[0]})", f"char::from({x[1]})"
            return self.literal(t)
        if k == "str":
            return self.text(env, d)
        if k == "tuple":
            xs = [self.value(env, x, d) for x in t[1:]]
            return tuple("(" + ", ".join(x[i] for x in xs) + ")" for i in range(2))
        if k == "array":
            xs = [self.value(env, t[1], d) for _ in range(t[2])]
            return tuple("[" + ", ".join(x[i] for x in xs) + "]" for i in range(2))
        if k == "struct":
            xs = [self.value(env, x, d) for x in self.t.structs[t[1]]]
            return (f"S{t[1]}(" + ", ".join(f"a{i}: {x[0]}" for i, x in enumerate(xs)) + ")", f"S{t[1]} {{ " + ", ".join(f"a{i}: {x[1]}" for i, x in enumerate(xs)) + " }")
        if k == "enum":
            i = r.randrange(len(self.t.enums[t[1]]))
            xs = [self.value(env, x, d) for x in self.t.enums[t[1]][i]]
            of = [f"({', '.join(x[j] for x in xs)})" if xs else "" for j in range(2)]
            return f"E{t[1]}.v{i}{of[0]}", f"E{t[1]}::V{i}{of[1]}"
        if k == "option":
            if r.random() < 0.3:
                return f"Option[{self.t.op(t[1])}].none", f"None::<{self.t.rust(t[1])}>"
            x = self.value(env, t[1], d)
            return f"Option.some({x[0]})", f"Some({x[1]})"
        if k == "box":
            x = self.value(env, t[1], d)
            return f"Box.new({x[0]})", f"Box::new({x[1]})"
        return self.list(env, t, d)

    def part(self, env, t):
        """A part of a variable, such as a field or an element."""
        r = self.r
        found = []
        for v in env:
            k, name = v["type"][0], v["name"]
            clone = "" if self.t.copies(t) else ".clone()"
            if k == "tuple":
                found += [(f"{name}.{i}{clone}",) * 2 for i, x in enumerate(v["type"][1:]) if x == t]
            elif k == "struct":
                found += [(f"{name}.a{i}{clone}",) * 2 for i, x in enumerate(self.t.structs[v["type"][1]]) if x == t]
            elif k == "array" and v["type"][1] == t:
                i = r.randrange(v["type"][2])
                found.append((f"{name}[{i}]{clone}",) * 2)
            elif k == "vec" and v["type"][1] == t:
                i = r.randrange(3)
                other = self.literal(t) if t[0] in RUST or t[0] in INTS else None
                if other and t[0] != "str":
                    found.append((f"({name}.get({i}).copied() orelse {other[0]})", f"{name}.get({i}).copied().unwrap_or({other[1]})"))
                elif r.random() < 0.1:
                    found.append((f"{name}[{i}]{clone}",) * 2)
        return r.choice(found) if found else None

    def integer(self, env, t, d):
        r, k = self.r, t[0]
        x = lambda u=t: self.value(env, u, d)
        a, b = x(), x()
        both = lambda f: (f(a[0], b[0]), f(a[1], b[1]))
        pick = r.random()
        if d < 0 or pick < 0.08:
            return self.literal(t)
        if pick < 0.17:
            op = r.choice("+-*+-")
            return both(lambda p, q: f"(hide({p}) {op} {q})")
        if pick < 0.22:
            op = r.choice("/%")
            n = r.randint(1, min(9, high(k)))
            return (f"(hide({a[0]}) {op} {n}_{k})", f"(hide({a[1]}) {op} {n}_{k})") if r.random() < 0.8 else both(lambda p, q: f"({p} {op} hide({q}))")
        if pick < 0.46:
            op = r.choice(["wrapping_add", "wrapping_sub", "wrapping_mul", "min", "max"])
            return both(lambda p, q: f"{p}.{op}({q})")
        if pick < 0.56:
            op = r.choice("&|^")
            return both(lambda p, q: f"({p} {op} {q})")
        if pick < 0.62:
            op, n = r.choice(["<<", ">>"]), r.randrange(bits(k))
            count = (f"{n}",) * 2 if r.random() < 0.8 else tuple(f"hide({x})" for x in self.value(env, ("u32",), d))
            return f"(hide({a[0]}) {op} {count[0]})", f"(hide({a[1]}) {op} {count[1]})"
        if pick < 0.66:
            return f"(~{a[0]})", f"(!{a[1]})"
        if pick < 0.7 and k[0] == "i":
            return f"(-hide({a[0]}))", f"(-hide({a[1]}))"
        if pick < 0.76:
            op = r.choice(["add", "sub", "mul", "div"])
            return f"({a[0]}.checked_{op}({b[0]}) orelse {self.literal(t)[0]})" if False else self.checked(env, t, op, a, b)
        if pick < 0.9:
            u = (r.choice(INTS),)
            y = x(u)
            if r.random() < 0.75:
                return f"{k}.truncate({y[0]})", f"({y[1]} as {k})"
            return f"{k}.saturate({y[0]})", f"sat!({k}, {y[1]})"
        if pick < 0.93:
            op = r.choice(["count_ones", "leading_zeros", "trailing_zeros"])
            return f"{k}.truncate({a[0]}.{op}())", f"({a[1]}.{op}() as {k})"
        if pick < 0.96:
            u = r.choice([v for v in env if v["type"][0] in ("vec", "str")] or [None])
            if u:
                return f"{k}.truncate({u['name']}.len())", f"({u['name']}.len() as {k})"
        if pick < 0.98:
            y = x(("f64",))
            return f"{k}.saturate({y[0]})", f"({y[1]} as {k})"
        c = x(("char",))
        return f"{k}.truncate(u32.from({c[0]}))", f"({c[1]} as u32 as {k})"

    def checked(self, env, t, op, a, b):
        x = self.value(env, t, 0)
        return f"({a[0]}.checked_{op}({b[0]}) orelse {x[0]})", f"{a[1]}.checked_{op}({b[1]}).unwrap_or_else(|| {x[1]})"

    def truth(self, env, d):
        r = self.r
        pick = r.random()
        if d < 0 or pick < 0.08:
            return self.literal(("bool",))
        if pick < 0.22:
            a, b = self.value(env, ("bool",), d), self.value(env, ("bool",), d)
            op = r.choice([("and", "&&"), ("or", "||")])
            return f"({a[0]} {op[0]} {b[0]})", f"({a[1]} {op[1]} {b[1]})"
        if pick < 0.3:
            a = self.value(env, ("bool",), d)
            return f"(not {a[0]})", f"(!{a[1]})"
        t = self.t.any(1) if pick < 0.5 else (r.choice(COMMON),)
        ops = ["==", "!="] if t[0] not in INTS and t[0] != "f64" else ["==", "!=", "<", "<=", ">", ">="]
        a, b, op = self.value(env, t, d), self.value(env, t, d), r.choice(ops)
        return f"({a[0]} {op} {b[0]})", f"({a[1]} {op} {b[1]})"

    def float(self, env, d):
        r = self.r
        pick = r.random()
        a, b = self.value(env, ("f64",), d), self.value(env, ("f64",), d)
        if d < 0 or pick < 0.2:
            return self.literal(("f64",))
        if pick < 0.75:
            op = r.choice("+-*/")
            return f"({a[0]} {op} {b[0]})", f"({a[1]} {op} {b[1]})"
        if pick < 0.85:
            op = r.choice(["sqrt", "abs", "floor", "ceil", "trunc"])
            return f"{a[0]}.{op}()", f"{a[1]}.{op}()"
        x = self.value(env, (r.choice(["i64", "u64", "i32", "u128"]),), d)
        return f"f64.round_from({x[0]})", f"({x[1]} as f64)"

    def text(self, env, d):
        r = self.r
        if d < 0 or r.random() < 0.3:
            return self.literal(("str",))
        a = b = ""
        for _ in range(r.randint(1, 3)):
            pick = r.random()
            if pick < 0.3:
                w = r.choice(["-", "x=", " é "])
                a, b = a + w, b + w
                continue
            t = r.choice([("i32",), ("u8",), ("u64",), ("i128",), ("bool",), ("char",), ("str",)])
            v = [x for x in env if x["type"] == t]
            if not v:
                continue
            name = r.choice(v)["name"]
            form = r.choice(["", "", ":5", ":05", ":x"]) if t[0] in ("u8", "u64") else r.choice(["", ":7"]) if t[0] in ("i32", "i128") else ""
            a, b = a + "{" + name + form + "}", b + "{" + name + form + "}"
        return f'String.format(f"{a}")', f'format!("{b}")'

    def list(self, env, t, d):
        r = self.r
        pick = r.random()
        sources = [v for v in env if v["type"][0] == "vec"]
        if sources and pick < 0.45:
            # Through an iterator.
            v = r.choice(sources)
            e, u = v["type"][1], t[1]
            x, body = self.closure(env, [("ref", e)], u, d)
            chain = [f"{v['name']}.iter()"] * 2
            if r.random() < 0.4:
                y, keep = self.closure(env, [("ref2", e)], ("bool",), 1)
                chain = [c + f".filter({k})" for c, k in zip(chain, keep)]
            if r.random() < 0.2:
                n = r.randrange(4)
                chain = [c + f".{r.choice(['skip', 'take'])}({n})" for c in chain[:1]] * 1 + chain[1:]
                chain[1] += chain[0][chain[0].rfind("."):]
            chain = [c + f".map({k})" for c, k in zip(chain, body)]
            return f"{chain[0]}.collect[Vec[{self.t.op(t[1])}]]()", f"{chain[1]}.collect::<Vec<_>>()"
        xs = [self.value(env, t[1], d) for _ in range(r.randint(0, 3))]
        if not xs:
            return f"Vec[{self.t.op(t[1])}].new()", f"Vec::<{self.t.rust(t[1])}>::new()"
        return f"Vec.from([{', '.join(x[0] for x in xs)}])", f"vec![{', '.join(x[1] for x in xs)}]"

    def closure(self, env, params, result, d):
        """A closure that copies what it needs from outside. `ref2` is a borrow of a borrow."""
        r = self.r
        inner, a, b = [], [], []
        for how, t in params:
            name = self.fresh()
            star = {"value": "", "ref": "&", "ref2": "& &"}[how]
            inner.append({"name": name, "type": t, "how": how})
            a.append(f"{name}: {star}{self.t.op(t)}")
            b.append(f"{name}: {star}{self.t.rust(t)}")
        captured = [v for v in env if v["how"] == "value" and self.t.copies(v["type"]) and not v.get("captured")]
        captured = r.sample(captured, min(len(captured), r.randint(0, 2)))
        names = [v["name"] for v in captured]
        saved, self.quiet = getattr(self, "quiet", False), True
        x = self.value(inner + [dict(v, var=False) for v in captured], result, d)
        self.quiet = saved
        used = [n for n in names if re.search(rf"\b{n}\b", x[0])]
        head = f"fn [{', '.join(used)}] " if used else "fn "
        return inner, (f"{head}({', '.join(a)}) effects [alloc, trap] -> {self.t.op(result)} {{ return {x[0]}; }}", f"move |{', '.join(b)}| -> {self.t.rust(result)} {{ {x[1]} }}")

    def applied(self, env, t, d):
        u = self.t.simple()
        x = self.value(env, u, d)
        _, f = self.closure(env, [("value", u)], t, d)
        return f"applied({f[0]}, {x[0]})", f"applied({f[1]}, {x[1]})"

    def call(self, env, t, d):
        """A call of a function that was made before."""
        r = self.r
        if getattr(self, "quiet", False):
            return None
        fit = [f for f in self.g.functions if f.result == t]
        if not fit:
            return None
        f = r.choice(fit)
        mine = [v for v in env if v.get("var") and v["how"] in ("value", "mut")]
        args, lent = [[], []], set()
        for _, u, how in f.params:
            if how == "mut":
                v = [x for x in mine if x["type"] == u and x["name"] not in lent]
                if not v:
                    return None
                v = r.choice(v)
                lent.add(v["name"])
                args[0].append("&mut *" + v["name"] if v["how"] == "mut" else "&mut " + v["name"])
                args[1].append(args[0][-1])
        rest = [v for v in env if v["name"] not in lent]
        k = 0
        out = [[], []]
        # What is lent to this call cannot be lent to one inside of it.
        self.quiet = True
        for _, u, how in f.params:
            if how == "mut":
                x = args[0][k], args[1][k]
                k += 1
            else:
                x = self.value(rest, u, d)
                if how == "ref":
                    x = f"&{x[0]}", f"&{x[1]}"
            out[0].append(x[0])
            out[1].append(x[1])
        self.quiet = False
        texts = [f"f{f.k}(fuel, h{', ' if o else ''}{', '.join(o)})" for o in out]
        if f.fails:
            other = self.value(rest, t, 0)
            if self.fails and r.random() < 0.5:
                return f"(try {texts[0]})", f"{texts[1]}?"
            return f"({texts[0]} catch _ => {other[0]})", f"{texts[1]}.unwrap_or_else(|_| {other[1]})"
        return texts[0], texts[1]

    # ---- statements ----

    def mix(self, v):
        n = self.t.number(v["type"])
        x = v["name"] if v["how"] != "value" else f"&{v['name']}"
        return (f"m{n}({x}, h);",) * 2

    def block(self, env, depth, count=None):
        env, out = list(env), [[], []]
        for _ in range(count or self.r.randint(1, 4)):
            a, b, ends = self.statement(env, depth)
            out[0] += a
            out[1] += b
            if ends:
                break
        return out

    def leave(self, env):
        """A way out of the function."""
        r = self.r
        if self.fails and r.random() < 0.5:
            x = self.value(env, ("u32",), 1)
            return (f"fail Bad.small({x[0]});", f"return Err(Bad::Small({x[1]}));") if r.random() < 0.6 else ("fail Bad.other;", "return Err(Bad::Other);")
        x = self.value(env, self.result, 2)
        return f"return {x[0]};", f"return Ok({x[1]});" if self.fails else f"return {x[1]};"

    def statement(self, env, depth):
        r = self.r
        pick = r.random()
        one = lambda p: ([p[0]], [p[1]], False)
        if pick < 0.3 or depth <= 0:
            t, name, var = self.t.any(), self.fresh(), r.random() < 0.5
            x = self.value(env, t, 3)
            env.append({"name": name, "type": t, "how": "value", "var": var})
            return one((f"{'var' if var else 'let'} {name}: {self.t.op(t)} = {x[0]};", f"let {'mut ' if var else ''}{name}: {self.t.rust(t)} = {x[1]};"))
        if pick < 0.36 and (x := self.through(env)):
            return one(x)
        if pick < 0.5:
            return one(self.assign(env) or self.mix(r.choice(env)) if env else ("h.add(1);",) * 2)
        if pick < 0.58 and env:
            return one(self.mix(r.choice(env)))
        inside = lambda extra=(): self.block(env + list(extra), depth - 1)
        if pick < 0.7:
            c, x = self.value(env, ("bool",), 2), inside()
            if r.random() < 0.5:
                y = inside()
                return [f"if {c[0]} {{", *x[0], "} else {", *y[0], "}"], [f"if {c[1]} {{", *x[1], "} else {", *y[1], "}"], False
            return [f"if {c[0]} {{", *x[0], "}"], [f"if {c[1]} {{", *x[1], "}"], False
        if pick < 0.82:
            return self.loop(env, depth)
        if pick < 0.93:
            m = self.match(env, depth)
            return m or one(("h.add(2);",) * 2)
        if pick < 0.95 and self.loops:
            label, jump = r.choice(self.loops), r.choice(["break", "continue"])
            c = self.value(env, ("bool",), 1)
            return one((f"if {c[0]} {{ {jump} {label}; }}", f"if {c[1]} {{ {jump} '{label}; }}"))
        if pick < 0.97:
            c = self.value(env, ("bool",), 2)
            x = self.leave(env)
            return one((f"if {c[0]} {{ {x[0]} }}", f"if {c[1]} {{ {x[1]} }}"))
        if self.t.structs and pick < 0.99:
            k = r.randrange(len(self.t.structs))
            self.quiet = True
            x, n = self.value(env, ("struct", k), 1), self.value(env, ("u32",), 1)
            self.quiet = False
            return one((f"h.add(behind(&{x[0]}, {n[0]}));", f"h.add(behind(&{x[1]}, {n[1]}));"))
        x = self.leave(env)
        return [x[0]], [x[1]], True

    def places(self, env):
        """What can be changed: the text, its type, and the variable that it is in."""
        r, places = self.r, []
        for v in env:
            if not v.get("var") and v["how"] != "mut":
                continue
            star = "*" if v["how"] == "mut" else ""
            places.append((star + v["name"], v["type"], v))
            k = v["type"][0]
            if k == "tuple":
                places += [(f"{v['name']}.{i}", t, v) for i, t in enumerate(v["type"][1:])]
            elif k == "struct":
                places += [(f"{v['name']}.a{i}", t, v) for i, t in enumerate(self.t.structs[v["type"][1]])]
            elif k == "array":
                places.append((f"{v['name']}[{r.randrange(v['type'][2])}]", v["type"][1], v))
        return places

    def through(self, env):
        """Changes a place through a borrow that comes from a function."""
        r, places = self.r, self.places(env)
        if not places:
            return None
        place, t, v = r.choice(places)
        others, z, n = [x for x in env if x is not v], self.fresh(), self.t.number(t)
        count = self.value(others, ("u32",), 1)
        does = [[], []]
        for _ in range(r.randint(1, 3)):
            x, how = self.value(others, t, 2), r.random()
            for d, y in zip(does, x):
                d.append(f"*{z} = {y};" if how < 0.5 else f"put({z}, &{y});")
                d += [f"m{n}({z}, h);"] * (how % 0.5 < 0.25)
        does = [" ".join(d + [f"m{n}({z}, h);"]) for d in does]
        if r.random() < 0.3:
            e = self.fresh()
            return (f"{{ let ({e}, {z}) = numbered(&mut {place}, {count[0]}); h.add(u64.from({e})); {does[0]} }}",
                    f"{{ let ({e}, {z}) = numbered(&mut {place}, {count[1]}); h.add({e} as u64); {does[1]} }}")
        out = self.leave(others)
        return (f"{{ let {z}: &mut {self.t.op(t)} = lent(&mut {place}, {count[0]}) catch e => {{ h.add(u64.from(e)); {out[0]} }}; {does[0]} }}",
                f"match lent(&mut {place}, {count[1]}) {{ Ok({z}) => {{ {does[1]} }}, Err(e) => {{ h.add(e as u64); {out[1]} }} }}")

    def assign(self, env):
        r, places = self.r, self.places(env)
        if not places:
            return None
        place, t, v = r.choice(places)
        k, others = t[0], [x for x in env if x is not v]
        if k in INTS and r.random() < 0.5:
            x, op = self.value(others, t, 2), r.choice(["+=", "-=", "*=", "^=", "|=", "&="])
            return f"{place} {op} {x[0]};", f"{place} {op} {x[1]};"
        if k == "vec" and r.random() < 0.8:
            name, u = place.lstrip("*"), t[1]
            pick = r.random()
            if pick < 0.5:
                x = self.value(others, u, 2)
                return f"{name}.push({x[0]});", f"{name}.push({x[1]});"
            if pick < 0.7:
                return f"let _ = {name}.pop();", f"let _ = {name}.pop();"
            if pick < 0.8:
                return (f"{name}.reverse();",) * 2
            if u[0] in INTS:
                return (f"{name}.sort();",) * 2
            n = r.randrange(3)
            return f"{name}.truncate({n});", f"{name}.truncate({n});"
        if k == "str" and r.random() < 0.6:
            x = self.value(others, ("str",), 1)
            name = place.lstrip("*")
            return f"{name}.push_str({x[0]}.as_str());", f"{name}.push_str({x[1]}.as_str());"
        x = self.value(env if self.t.copies(t) else others, t, 2)
        return f"{place} = {x[0]};", f"{place} = {x[1]};"

    def loop(self, env, depth):
        r = self.r
        label = f"l{self.fresh()}"
        self.loops.append(label)
        pick, stop = r.random(), "if not fuel.more() { break; }"
        lists = [v for v in env if v["type"][0] in ("vec", "array") and not v.get("var")]
        if pick < 0.4 and lists:
            v, name = r.choice(lists), self.fresh()
            x = self.block(env + [{"name": name, "type": v["type"][1], "how": "ref"}], depth - 1)
            source = f"&{v['name']}" if v["how"] == "value" else v["name"]
            if v["how"] == "mut":
                source = f"&*{v['name']}"
                x = self.block([e for e in env if e is not v] + [{"name": name, "type": v["type"][1], "how": "ref"}], depth - 1)
            head = f"label {label} for {name} in {source} {{", f"'{label}: for {name} in {source} {{"
        elif pick < 0.8:
            t, name, n = r.choice(COMMON), self.fresh(), r.randint(0, 5)
            x = self.block(env + [{"name": name, "type": (t,), "how": "value"}], depth - 1)
            dots = r.choice(["..", "..="])
            back = r.random() < 0.2
            span = f"0_{t}{dots}{n}"
            head = f"label {label} for {name} in {f'({span}).rev()' if back else span} {{", f"'{label}: for {name} in {f'({span}).rev()' if back else span} {{"
        else:
            c = self.value(env, ("bool",), 2)
            x = self.block(env, depth - 1)
            head = f"label {label} while {c[0]} {{", f"'{label}: while {c[1]} {{"
        self.loops.pop()
        return [head[0], stop, *x[0], "}"], [head[1], "if !fuel.more() { break; }", *x[1], "}"], False

    def match(self, env, depth):
        r = self.r
        v = [x for x in env if x["type"][0] in ("enum", "option") or x["type"][0] in COMMON]
        if not v:
            return None
        v = r.choice(v)
        t, k = v["type"], v["type"][0]
        by_borrow = v["how"] != "value" or r.random() < 0.7
        subject = v["name"] if v["how"] != "value" else f"&{v['name']}" if by_borrow else self.read(v)[0]
        if v["how"] == "mut":
            subject = f"&*{v['name']}"
        rest = [e for e in env if e is not v] if v["how"] == "mut" else [dict(e, var=False) if e is v else e for e in env]
        out = [[], []]

        def arm(patterns, extra, guard=True):
            x = self.block(rest + extra, depth - 1)
            g = self.value(rest + extra, ("bool",), 1) if guard == "must" or guard and r.random() < 0.25 else None
            out[0].extend([f"{patterns[0]}{f' if {g[0]}' if g else ''} => {{", *x[0], "}"])
            out[1].extend([f"{patterns[1]}{f' if {g[1]}' if g else ''} => {{", *x[1], "}"])
            return g is None

        if k in COMMON:
            subject = (f"{'*' if v['how'] != 'value' else ''}{v['name']}",) * 2
            a = 0
            for _ in range(r.randint(1, 3)):
                a += r.randint(0, 4)
                arm((r.choice([f"{a}", f"{a} | {a + 2}", f"{a}..={a + 4}"]),) * 2, [])
                a += 5
            arm(("_", "_"), [], False)
            return [f"match {subject[0]} {{", *out[0], "}"], [f"match {subject[1]} {{", *out[1], "}"], False
        how = "ref" if by_borrow else "value"
        cases = [(f"Option.some", "Some", [t[1]]), ("Option.none", "None", [])] if k == "option" else [(f"E{t[1]}.v{i}", f"E{t[1]}::V{i}", p) for i, p in enumerate(self.t.enums[t[1]])]
        r.shuffle(cases)
        whole = r.random() < 0.3
        for i, (a, b, parts) in enumerate(cases[:-1] if whole else cases):
            for guarded in ([True, False] if r.random() < 0.3 else [False]):
                extra = [{"name": self.fresh(), "type": p, "how": how} if r.random() < 0.8 else None for p in parts]
                of = f"({', '.join(e['name'] if e else '_' for e in extra)})" if parts else ""
                arm((a + of, b + of), [e for e in extra if e], "must" if guarded else False)
        if whole:
            arm(("_", "_"), [], False)
        return [f"match {subject} {{", *out[0], "}"], [f"match {subject} {{", *out[1], "}"], False

    def write(self):
        env = [{"name": n, "type": t, "how": how, "var": how == "mut"} for n, t, how in self.params]
        body = self.block(env, 3, self.r.randint(2, 6))
        # What it gives in the end, and before that everything that it has.
        self.loops = []
        for v in env:
            for i, x in enumerate(self.mix(v)):
                body[i].append(x)
        last = self.value(env, self.result, 2)
        body[0].append(f"return {last[0]};")
        body[1].append(f"return {'Ok(' + last[1] + ')' if self.fails else last[1]};")
        mark = {"value": "", "ref": "&", "mut": "&mut "}
        pa = ", ".join(["fuel: &mut Fuel", "h: &mut H"] + [f"{n}: {mark[how]}{self.t.op(t)}" for n, t, how in self.params])
        pb = ", ".join(["fuel: &mut Fuel", "h: &mut H"] + [f"{n}: {mark[how]}{self.t.rust(t)}" for n, t, how in self.params])
        ret = self.t.rust(self.result)
        a = [f"fn f{self.k}({pa}){' fails Bad' if self.fails else ''} effects [alloc, trap] -> {self.t.op(self.result)} {{", "h.add(3);", *body[0], "}", ""]
        b = [f"fn f{self.k}({pb}) -> {f'Result<{ret}, Bad>' if self.fails else ret} {{", "h.add(3);", *body[1], "}"]
        return a, b


class Program:
    def __init__(self, seed, count):
        r = self.r = random.Random(seed)
        t = self.types = Types(r)
        for _ in range(r.randint(1, 3)):
            t.structs.append([t.any(1) for _ in range(r.randint(1, 4))])
            t.enums.append([[t.any(1) for _ in range(r.randint(0, 2))] for _ in range(r.randint(2, 4))])
        self.functions, a, b = [], [], []
        for k in range(count):
            f = Function(self, k)
            x, y = f.write()
            self.functions.append(f)
            a += x
            b += y
        for k, fields in enumerate(t.structs):
            numbers = [i for i, x in enumerate(fields) if x[0] in INTS]
            s = " ^ ".join([f"u64.truncate(self.a{i})" for i in numbers] or ["7_u64"]), " ^ ".join([f"(self.a{i} as u64)" for i in numbers] or ["7_u64"])
            a.append(f"impl Look for S{k} {{ fn look(&self, n: u32) -> u64 {{ return ({s[0]}).wrapping_add(u64.from(n)); }} }}")
            b.append(f"impl Look for S{k} {{ fn look(&self, n: u32) -> u64 {{ ({s[1]}).wrapping_add(n as u64) }} }}")
        for f in self.functions:
            # Outside of the functions there is nothing to call them with.
            f.names, f.quiet = 0, True
            f.loops = []
            lines, env = [[], []], []
            for n, u, how in f.params:
                x = f.value([], u, 2)
                lines[0].append(f"var {n}: {t.op(u)} = {x[0]};")
                lines[1].append(f"let mut {n}: {t.rust(u)} = {x[1]};")
                env.append(({"value": "", "ref": "&", "mut": "&mut "}[how] + n))
            call = f"f{f.k}(&mut fuel, &mut h{''.join(', ' + e for e in env)})"
            n = t.number(f.result)
            start = ("var fuel: Fuel = Fuel(left: 400); var h: H = H(s: 1);", "let mut fuel = Fuel { left: 400 }; let mut h = H { s: 1 };")
            if f.fails:
                lines[0].append(f"let y: {t.op(f.result)} = {call} catch e => {{ match e {{ Bad.small(n) => {{ h.add(u64.from(n)); }} Bad.other => {{ h.add(12); }} }} io.println(f\"{{h.s}}\"); return; }};")
                lines[1].append(f"let y = match {call} {{ Ok(y) => y, Err(e) => {{ match e {{ Bad::Small(n) => h.add(n as u64), Bad::Other => h.add(12) }} println!(\"{{}}\", h.s); return; }} }};")
            else:
                lines[0].append(f"let y: {t.op(f.result)} = {call};")
                lines[1].append(f"let y = {call};")
            tail = f"m{n}(&y, &mut h);" + "".join(f" m{t.number(u)}(&{x}, &mut h);" for x, u, how in f.params if how != "value")
            a += ["@test", f"fn t{f.k}() effects [alloc, io, trap] {{", start[0], *lines[0], tail, 'io.println(f"{h.s}");', "}", ""]
            b += [f"fn t{f.k}() {{ {start[1]} {' '.join(lines[1])} {tail} println!(\"{{}}\", h.s); }}"]
        x, y = t.mixers()
        types = [[], []]
        for k, fields in enumerate(t.structs):
            types[0].append(f"@derive(Clone, PartialEq) struct S{k} {{ {' '.join(f'a{i}: {t.op(x)},' for i, x in enumerate(fields))} }}")
            types[1].append(f"#[derive(Clone, PartialEq)] struct S{k} {{ {' '.join(f'a{i}: {t.rust(x)},' for i, x in enumerate(fields))} }}")
        for k, variants in enumerate(t.enums):
            show = lambda of, name: " ".join(f"{name}{i}{'(' + ', '.join(map(of, p)) + ')' if p else ''}," for i, p in enumerate(variants))
            types[0].append(f"@derive(Clone, PartialEq) enum E{k} {{ {show(t.op, 'v')} }}")
            types[1].append(f"#[derive(Clone, PartialEq)] enum E{k} {{ {show(t.rust, 'V')} }}")
        self.opoka = OPOKA_HEAD + "\n".join(types[0] + x + a) + "\n"
        cases = " ".join(f"{k} => t{k}()," for k in range(count))
        main = f"fn main() {{ let k: u32 = std::env::args().nth(1).unwrap().parse().unwrap(); match k {{ {cases} _ => {{}} }} }}\n"
        self.rust = RUST_HEAD + "\n".join(types[1] + y + b) + "\n" + main


WAYS = {"interpreter": [], "native": ["--native"], "cranelift": ["--release", "--backend", "cranelift"], "llvm": ["--release", "--backend", "llvm"]}


def run(program, opc, place, ways):
    """What is wrong with a program, or nothing; and how many cases ended well and with a trap."""
    a, b = place / "program.op", place / "program.rs"
    a.write_text(program.opoka)
    b.write_text(program.rust)
    done = subprocess.run(["rustc", "--edition", "2021", "-C", "overflow-checks=on", "-C", "debuginfo=0", "-A", "warnings", "-o", place / "rust", b], capture_output=True, text=True)
    if done.returncode:
        return f"Rust refuses it:\n{done.stderr[:1500]}", 0, 0
    subprocess.run([opc, "fmt", "--write", a], capture_output=True)
    expected = []
    for k in range(len(program.functions)):
        ran = subprocess.run([place / "rust", str(k)], capture_output=True, text=True)
        expected.append(ran.stdout.strip() if ran.returncode == 0 else "trap" if ran.returncode == 101 else f"status {ran.returncode}: {ran.stderr[-300:]}")
    for way in ways:
        ran = subprocess.run([opc, "test", "--json", *WAYS[way], a], capture_output=True, text=True)
        try:
            tests = json.loads(ran.stdout)["tests"]
        except (json.JSONDecodeError, KeyError):
            return f"{way}: {(ran.stdout + ran.stderr)[:1800]}", 0, 0
        for k, (test, want) in enumerate(zip(tests, expected)):
            out = test["output"].strip()
            got = out if test["ok"] else "trap" if "trap: " in out else out
            if got != want:
                return f"{way}: t{k} gives {out[:400]!r}, and Rust {want!r}", 0, 0
    traps = expected.count("trap")
    return None, len(expected) - traps, traps


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--opc", default=str(ROOT / "compiler/target/release/opc"))
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--count", type=int, default=20)
    p.add_argument("--functions", type=int, default=12)
    p.add_argument("--ways", default=",".join(WAYS))
    p.add_argument("--keep", help="where programs with a difference go")
    a = p.parse_args()
    wrong = fine = traps = 0
    for k in range(a.count):
        seed = a.seed * 100_000 + k
        program = Program(seed, a.functions)
        with tempfile.TemporaryDirectory() as folder:
            problem, x, y = run(program, a.opc, Path(folder), a.ways.split(","))
            fine, traps = fine + x, traps + y
            if problem:
                wrong += 1
                print(f"program {seed}: {problem}\n")
                if a.keep:
                    shutil.copytree(folder, Path(a.keep) / str(seed), dirs_exist_ok=True)
    print(f"{a.count} programs, {fine} cases with the same result, {traps} with a trap in both, {wrong} programs with a difference")
    sys.exit(wrong > 0)


if __name__ == "__main__":
    main()
