#!/usr/bin/env python3
"""Writes random programs whose functions call each other in circles, in Opoka and in Rust, and compares what they do.

    circles.py [--opc PATH] [--seed N] [--count N] [--functions N] [--keep DIR] [--ways WAY,...] [--seconds N]

The optimiser copies functions into each other, and what it knows about one goes to the others. In circles there is no first one,
so this is where it can go on for ever, or believe something too early. `programs.py` has no such functions. Here every function may
call every other one, directly, through a table, a trait object or a closure, with numbers, borrows, structs, spans, options and
failures. All of them count their calls down in one place, so each program ends.

A compiler that needs more than `--seconds` is a mistake too. The exit code is 1 if there is one.
"""
import argparse
import random
import resource
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
WAYS = {
    "interpreter": None,
    "quick": [],
    "cranelift": ["--release", "--backend", "cranelift"],
    "llvm": ["--release", "--backend", "llvm"],
}
KINDS = ["number", "small", "borrow", "pair", "span", "option", "fails", "method", "nothing"]

HEAD = (
    """use std.io;

@derive(Copy, Clone)
struct Pair {
    x: i64,
    y: i32,
}

struct Work {
    left: u32,
    sum: u64,
    list: Vec[i64],
    last: Pair,
}

@derive(Copy, Clone)
enum Wrong {
    odd,
    large(i64),
}

trait Turn {
    fn turn(&self, n: i64, w: &mut Work) effects [alloc, trap] -> i64;
}

struct Plain {
    by: i64,
}

struct Double {
    a: Plain,
    b: i32,
}

""",
    """#![allow(warnings, arithmetic_overflow, unconditional_panic)]
#[derive(Copy, Clone)]
struct Pair { x: i64, y: i32 }
struct Work { left: u32, sum: u64, list: Vec<i64>, last: Pair }
#[derive(Copy, Clone)]
enum Wrong { odd, large(i64) }
trait Turn { fn turn(&self, n: i64, w: &mut Work) -> i64; }
struct Plain { by: i64 }
struct Double { a: Plain, b: i32 }

""",
)


class Program:
    def __init__(self, seed, functions):
        self.r = random.Random(seed)
        r = self.r
        self.n = r.randrange(2, functions + 1)
        self.kinds = [r.choice(KINDS) for _ in range(self.n)]
        self.kinds[0] = "number"
        self.numbers = [i for i, k in enumerate(self.kinds) if k == "number"]
        # Each function may call a few others only, so that there are circles of all sizes and functions outside of them.
        self.near = [r.sample(range(self.n), min(self.n, r.randrange(1, 4))) for _ in range(self.n)]
        ax, rs = HEAD
        methods = ["", ""]
        for i in range(self.n):
            a, b = self.function(i)
            if self.kinds[i] == "method":
                methods = [methods[0] + a, methods[1] + b]
            else:
                ax, rs = ax + a, rs + b
        if methods[0]:
            ax, rs = ax + f"impl Work {{\n{methods[0]}}}\n\n", rs + f"impl Work {{\n{methods[1]}}}\n\n"
        for name, by in (("Plain", "self.by"), ("Double", "self.a.by")):
            f = r.choice(self.numbers)
            ax += f"impl Turn for {name} {{\n    fn turn(&self, n: i64, w: &mut Work) effects [alloc, trap] -> i64 {{\n        return f{f}(n.wrapping_add({by}), 3, w);\n    }}\n}}\n\n"
            rs += f"impl Turn for {name} {{ fn turn(&self, n: i64, w: &mut Work) -> i64 {{ return f{f}(n.wrapping_add({by}), 3, w); }} }}\n"
        ax += "fn apply[F: FnMut(i64, &mut Work) effects [alloc, trap] -> i64](f: &mut F, n: i64, w: &mut Work) effects [alloc, trap] -> i64 {\n    return f(n, w) ^ f(n + 1, w);\n}\n\n"
        rs += "fn apply<F: FnMut(i64, &mut Work) -> i64>(f: &mut F, n: i64, w: &mut Work) -> i64 { return f(n, w) ^ f(n + 1, w); }\n"
        table = [r.choice(self.numbers) for _ in range(3)]
        ax += "const TABLE: [fn(i64, i32, &mut Work) effects [alloc, trap] -> i64; 3] = [" + ", ".join(f"f{t}" for t in table) + "];\n\n"
        rs += "const TABLE: [fn(i64, i32, &mut Work) -> i64; 3] = [" + ", ".join(f"f{t}" for t in table) + "];\n"
        starts = [(r.randrange(-50, 50), r.randrange(-9, 9), r.choice([0, 1, 5, 60, 700, 4000])) for _ in range(5)]
        ax += "fn main() effects [alloc, io, trap] {\n"
        rs += "fn main() {\n"
        for a, b, left in starts:
            ax += f"    {{\n        var w: Work = Work(left: {left}, sum: 1, list: Vec.new(), last: Pair(x: 1, y: 2));\n        let r: i64 = f0({a}, {b}, &mut w);\n        io.println(f\"{{r}} {{w.sum}} {{w.left}} {{w.list.len()}} {{w.last.x}} {{w.last.y}}\");\n    }}\n"
            rs += f"    {{ let mut w = Work {{ left: {left}, sum: 1, list: Vec::new(), last: Pair {{ x: 1, y: 2 }} }}; let r = f0({a}, {b}, &mut w); println!(\"{{}} {{}} {{}} {{}} {{}} {{}}\", r, w.sum, w.left, w.list.len(), w.last.x, w.last.y); }}\n"
        self.opoka, self.rust = ax + "}\n", rs + "}\n"

    # Everything below gives the text in both languages. `n` and `m` are always there, an `i64` and an `i32`.

    def wide(self, d, i):
        """An i64."""
        r = self.r
        k = r.randrange(14) if d else r.randrange(4)
        if k == 0:
            c = str(r.choice([0, 1, 2, 3, 7, 10, 64, 255, 1 << 31, (1 << 62) + 5]))
            return c, c + "i64"
        if k < 3:
            return "n", "n"
        if k == 3:
            return "i64.from(m)", "i64::from(m)"
        if k == 4:
            return "w.last.x", "w.last.x"
        if k < 8:
            (a, x), (b, y) = self.wide(d - 1, i), self.wide(d - 1, i)
            if r.random() < 0.04:
                return f"(({a}) * n)", f"(({x}) * n)"
            op = r.choice(["wrapping_add", "wrapping_sub", "wrapping_mul", "min", "max"])
            return f"({a} as i64).{op}({b})", f"({x} as i64).{op}({y})"
        if k == 8:
            (a, x), (b, y) = self.wide(d - 1, i), self.wide(d - 1, i)
            op = r.choice("&|^")
            return f"(({a}) {op} ({b}))", f"(({x}) {op} ({y}))"
        if k == 9:
            (a, x), c = self.wide(d - 1, i), r.randrange(1, 64)
            return f"(({a}) >> {c})", f"(({x}) >> {c})"
        if k == 10:
            (a, x), c = self.wide(d - 1, i), r.choice([1, 2, 3, 8, 10, 1000])
            op = r.choice("/%")
            return f"(({a}) {op} {c})", f"(({x}) {op} {c})"
        if k == 11:
            (t, x), (a, y), (b, z) = self.truth(d - 1, i), self.wide(d - 1, i), self.wide(d - 1, i)
            return f"({t} ? {a} : {b})", f"(if {x} {{ {y} }} else {{ {z} }})"
        return self.call(i, d - 1)

    def narrow(self, d, i):
        """An i32."""
        r = self.r
        k = r.randrange(6) if d else r.randrange(3)
        if k == 0:
            c = str(r.choice([0, 1, 2, 5, 31, 100]))
            return c, c
        if k < 3:
            return "m", "m"
        if k == 3:
            a, x = self.wide(d - 1, i)
            return f"i32.truncate({a})", f"(({x}) as i32)"
        (a, x), (b, y) = self.narrow(d - 1, i), self.narrow(d - 1, i)
        op = r.choice(["wrapping_add", "wrapping_sub", "wrapping_mul", "min", "max"])
        return f"({a} as i32).{op}({b})", f"({x} as i32).{op}({y})"

    def truth(self, d, i):
        r = self.r
        k = r.randrange(6) if d else r.randrange(2)
        if k < 4:
            part = self.wide if r.random() < 0.6 else self.narrow
            (a, x), (b, y) = part(d and d - 1, i), part(0, i)
            op = r.choice(["<", "<=", ">", ">=", "==", "!="])
            return f"(({a}) {op} ({b}))", f"(({x}) {op} ({y}))"
        if k == 4:
            return "((w.sum & 1) == 0)", "((w.sum & 1) == 0)"
        (a, x), (b, y) = self.truth(d - 1, i), self.truth(d - 1, i)
        op = r.choice([("and", "&&"), ("or", "||")])
        return f"({a} {op[0]} {b})", f"({x} {op[1]} {y})"

    def call(self, i, d):
        """A call as an i64."""
        r = self.r
        k = r.random()
        if k < 0.08:
            (a, x), (b, y), j = self.wide(d, i) if d > 0 else ("n", "n"), self.narrow(0, i), r.randrange(3)
            t = r.choice([str(j), "TABLE_AT"])
            ta, tr = (t, t) if t != "TABLE_AT" else ("usize.truncate(w.sum % 3)", "((w.sum % 3) as usize)")
            return f"TABLE[{ta}]({a}, {b}, w)", f"TABLE[{tr}]({x}, {y}, w)"
        if k < 0.13:
            a, x = self.wide(0, i)
            return f"apply(&mut fn (n: i64, w: &mut Work) -> i64 {{ return f{self.one(i)}(n, 1, w); }}, {a}, w)", f"apply(&mut |n: i64, w: &mut Work| -> i64 {{ return f{self.last}(n, 1, w); }}, {x}, w)"
        if k < 0.18:
            a, x = self.wide(0, i)
            c = r.randrange(9)
            what = r.choice([(f"&Plain(by: {c})", f"&Plain {{ by: {c} }}"), (f"&Double(a: Plain(by: {c}), b: 1)", f"&Double {{ a: Plain {{ by: {c} }}, b: 1 }}")])
            return f"turn_it({what[0]}, {a}, w)", f"turn_it({what[1]}, {x}, w)"
        j = r.choice(self.near[i])
        (a, x), (b, y) = self.wide(max(d, 0), i), self.narrow(0, i)
        kind = self.kinds[j]
        if kind == "number":
            return f"f{j}({a}, {b}, w)", f"f{j}({x}, {y}, w)"
        if kind == "small":
            return f"i64.from(f{j}({b}, w))", f"i64::from(f{j}({y}, w))"
        if kind == "pair":
            return f"f{j}(Pair(x: {a}, y: {b}), w).x", f"f{j}(Pair {{ x: {x}, y: {y} }}, w).x"
        if kind == "option":
            return f"(f{j}({a}, w) orelse 5)", f"f{j}({x}, w).unwrap_or(5)"
        if kind == "fails":
            return f"(f{j}({a}, {b}, w) catch _ => -3)", f"f{j}({x}, {y}, w).unwrap_or(-3)"
        if kind == "method":
            return f"w.f{j}({a})", f"{{ let t = {x}; w.f{j}(t) }}"
        return self.wide(0, i)  # those that are statements

    def one(self, i):
        self.last = self.r.choice(self.numbers)
        return self.last

    def statement(self, i, d, vary):
        r = self.r
        k = r.randrange(11)
        if k < 2:
            a, x = self.wide(2, i)
            return f"w.sum = w.sum.wrapping_mul(31).wrapping_add(u64.truncate({a}));", f"w.sum = w.sum.wrapping_mul(31).wrapping_add(({x}) as u64);"
        if k == 2 and vary:
            a, x = self.wide(2, i)
            return f"n = {a};", f"n = {x};"
        if k == 3 and vary:
            a, x = self.narrow(2, i)
            return f"m = {a};", f"m = {x};"
        if k == 4:
            a, x = self.wide(1, i)
            return f"if w.list.len() < 40 {{ let t{d}{self.fresh()}: i64 = {a}; w.list.push(t{d}{self.count}); }}", f"if w.list.len() < 40 {{ let t = {x}; w.list.push(t); }}"
        if k == 5:
            return "let _ = w.list.pop();", "let _ = w.list.pop();"
        if k == 6 and d:
            (t, y), (a, x), (b, z) = self.truth(1, i), self.statement(i, d - 1, vary), self.statement(i, d - 1, vary)
            return f"if {t} {{ {a} }} else {{ {b} }}", f"if {y} {{ {x} }} else {{ {z} }}"
        if k == 7 and d:
            (a, x), v, c = self.statement(i, d - 1, vary), f"k{self.fresh()}", r.choice([1, 2, 3, 5])
            return f"for {v} in 0_i64..{c} {{ if w.left == 0 {{ break; }} w.last.x = w.last.x.wrapping_add({v}); {a} }}", f"for {v} in 0i64..{c} {{ if w.left == 0 {{ break; }} w.last.x = w.last.x.wrapping_add({v}); {x} }}"
        if k == 8:
            (a, x), (b, y) = self.wide(1, i), self.narrow(1, i)
            v = f"p{self.fresh()}"
            return f"let {v}: Pair = Pair(x: {a}, y: {b}); w.last = {v};", f"let {v} = Pair {{ x: {x}, y: {y} }}; w.last = {v};"
        j = r.choice(self.near[i])
        kind = self.kinds[j]
        if kind == "borrow":
            a, x = self.wide(1, i)
            v = f"b{self.fresh()}"
            return f"var {v}: i64 = {a}; f{j}(&mut {v}, w); w.last.x ^= {v};", f"let mut {v}: i64 = {x}; f{j}(&mut {v}, w); w.last.x ^= {v};"
        if kind == "span":
            v = f"a{self.fresh()}"
            c = [r.randrange(-9, 99) for _ in range(r.randrange(1, 6))]
            return (f"let {v}: [i64; {len(c)}] = [{', '.join(map(str, c))}]; w.sum ^= u64.truncate(f{j}({v}.span(), w));",
                    f"let {v}: [i64; {len(c)}] = [{', '.join(map(str, c))}]; w.sum ^= f{j}(&{v}, w) as u64;")
        if kind == "nothing":
            a, x = self.narrow(1, i)
            return f"f{j}({a}, w);", f"f{j}({x}, w);"
        a, x = self.call(i, 1)
        return f"w.last.y = w.last.y.wrapping_add(i32.truncate({a}));", f"w.last.y = w.last.y.wrapping_add(({x}) as i32);"

    def fresh(self):
        self.count = getattr(self, "count", 0) + 1
        return self.count

    def function(self, i):
        r = self.r
        kind = self.kinds[i]
        mark = r.choice([("", "")] * 5 + [("@inline(always)\n", ""), ("@inline(never)\n", ""), ("@cold\n", "")])[0]
        vary = r.random() < 0.6
        out, ends = [], ("0", "0")
        first = [("var n: i64 = a;", "let mut n: i64 = a;") if vary else ("let n: i64 = a;", "let n: i64 = a;"),
                 ("var m: i32 = b;", "let mut m: i32 = b;") if vary else ("let m: i32 = b;", "let m: i32 = b;")]
        a, x = self.wide(3, i)
        b, y = self.narrow(2, i)
        some = lambda: [self.statement(i, 2, vary) for _ in range(r.randrange(1, 4))]
        t, u = self.truth(1, i)
        clause = "effects [alloc, trap]"
        if kind == "number":
            sig = f"fn f{i}(a: i64, b: i32, w: &mut Work) {clause} -> i64", f"fn f{i}(a: i64, b: i32, w: &mut Work) -> i64"
            stop, last = ("return a;", "return a;"), (f"return {a};", f"return {x};")
        elif kind == "small":
            sig = f"fn f{i}(b: i32, w: &mut Work) {clause} -> i32", f"fn f{i}(b: i32, w: &mut Work) -> i32"
            first[0] = first[0][0].replace("= a", "= i64.from(b) * 3"), first[0][1].replace("= a", "= i64::from(b) * 3")
            stop, last = ("return b;", "return b;"), (f"return {b};", f"return {y};")
        elif kind == "borrow":
            sig = f"fn f{i}(c: &mut i64, w: &mut Work) {clause}", f"fn f{i}(c: &mut i64, w: &mut Work)"
            first = [(p.replace("= a", "= *c").replace("= b", "= 4"), q.replace("= a", "= *c").replace("= b", "= 4")) for p, q in first]
            stop, last = ("return;", "return;"), (f"*c = {a};", f"let t = {x}; *c = t;")
        elif kind == "pair":
            sig = f"fn f{i}(p: Pair, w: &mut Work) {clause} -> Pair", f"fn f{i}(p: Pair, w: &mut Work) -> Pair"
            first = [(p.replace("= a", "= p.x").replace("= b", "= p.y"), q.replace("= a", "= p.x").replace("= b", "= p.y")) for p, q in first]
            stop, last = ("return p;", "return p;"), (f"return Pair(x: {a}, y: {b});", f"return Pair {{ x: {x}, y: {y} }};")
        elif kind == "span":
            sig = f"fn f{i}(v: Span[i64], w: &mut Work) {clause} -> i64", f"fn f{i}(v: &[i64], w: &mut Work) -> i64"
            first = [(p.replace("= a", "= v[0]").replace("= b", "= i32.truncate(v.len())"), q.replace("= a", "= v[0]").replace("= b", "= v.len() as i32")) for p, q in first]
            stop = "return 1;", "return 1;"
            last = (f"if v.len() == 1 {{ return {a}; }} let h: usize = v.len() / 2; return f{i}(v[0..h], w) ^ f{i}(v[h..v.len()], w);", f"if v.len() == 1 {{ return {x}; }} let h = v.len() / 2; return f{i}(&v[0..h], w) ^ f{i}(&v[h..], w);")
        elif kind == "option":
            sig = f"fn f{i}(a: i64, w: &mut Work) {clause} -> Option[i64]", f"fn f{i}(a: i64, w: &mut Work) -> Option<i64>"
            first[1] = first[1][0].replace("= b", "= 6"), first[1][1].replace("= b", "= 6")
            stop, last = ("return Option.none;", "return None;"), (f"return {t} ? Option.some({a}) : Option.none;", f"return if {u} {{ Some({x}) }} else {{ None }};")
        elif kind == "fails":
            sig = f"fn f{i}(a: i64, b: i32, w: &mut Work) fails Wrong {clause} -> i64", f"fn f{i}(a: i64, b: i32, w: &mut Work) -> Result<i64, Wrong>"
            stop = "fail Wrong.odd;", "return Err(Wrong::odd);"
            j = next((j for j in self.near[i] if self.kinds[j] == "fails"), None)
            more = (f"let q: i64 = try f{j}(n, m, w);", f"let q: i64 = f{j}(n, m, w)?;") if j is not None else ("let q: i64 = 1;", "let q: i64 = 1;")
            last = (f"{more[0]} if {t} {{ fail Wrong.large(q); }} return q ^ {a};", f"{more[1]} if {u} {{ return Err(Wrong::large(q)); }} return Ok(q ^ {x});")
        elif kind == "method":
            sig = f"fn f{i}(&mut self, a: i64) {clause} -> i64", f"fn f{i}(&mut self, a: i64) -> i64"
            first = [("let w: &mut Work = self;", "let w: &mut Work = self;"), first[0], (first[1][0].replace("= b", "= 7"), first[1][1].replace("= b", "= 7"))]
            stop, last = ("return a;", "return a;"), (f"return {a};", f"return {x};")
        else:
            sig = f"fn f{i}(b: i32, w: &mut Work) {clause}", f"fn f{i}(b: i32, w: &mut Work)"
            first[0] = first[0][0].replace("= a", "= 11"), first[0][1].replace("= a", "= 11")
            stop, last = ("return;", "return;"), self.statement(i, 2, vary)
        guard = [("if w.left == 0 { " + stop[0] + " } w.left -= 1;", "if w.left == 0 { " + stop[1] + " } w.left -= 1;")]
        if kind == "method":
            guard = [("if self.left == 0 { return a; } self.left -= 1;", "if self.left == 0 { return a; } self.left -= 1;")]
        lines = guard + first + some() + [last]
        ax = f"{mark}{sig[0]} {{\n" + "".join(f"    {l[0]}\n" for l in lines) + "}\n\n"
        rs = f"{sig[1]} {{\n" + "".join(f"    {l[1]}\n" for l in lines) + "}\n\n"
        return ax, rs


TURN = ("@inline(never)\nfn turn_it(t: &dyn Turn, n: i64, w: &mut Work) effects [alloc, trap] -> i64 {\n    return t.turn(n, w);\n}\n\n", "fn turn_it(t: &dyn Turn, n: i64, w: &mut Work) -> i64 { return t.turn(n, w); }\n")


def much_stack():
    """Calls go 4,000 deep, and what is copied into one function makes it need more of the stack than Rust's."""
    resource.setrlimit(resource.RLIMIT_STACK, (1 << 30, resource.getrlimit(resource.RLIMIT_STACK)[1]))


def outcome(command, seconds):
    try:
        r = subprocess.run(command, capture_output=True, text=True, timeout=seconds, preexec_fn=much_stack)
    except subprocess.TimeoutExpired:
        return "it does not end"
    if r.returncode == 0:
        return r.stdout
    return r.stdout + "trap" if r.returncode in (101, 134, -6, 132, -4, 133, -5) or "trap" in r.stderr else f"{r.stdout}status {r.returncode}: {r.stderr[-600:]}"


def run(p, opc, place, ways, seconds):
    a, b = place / "program.op", place / "program.rs"
    a.write_text(p.opoka + TURN[0])
    b.write_text(p.rust + TURN[1])
    done = subprocess.run(["rustc", "--edition", "2021", "-C", "overflow-checks=on", "-C", "debuginfo=0", "-A", "warnings", "-o", place / "rust", b], capture_output=True, text=True)
    if done.returncode:
        return f"Rust refuses it:\n{done.stderr[:1500]}", ""
    want = outcome([place / "rust"], seconds)
    subprocess.run([opc, "fmt", "--write", a], capture_output=True)
    for way in ways:
        if WAYS[way] is None:
            got = outcome([opc, "run", a], seconds)
        else:
            try:
                built = subprocess.run([opc, "build", *WAYS[way], "-o", place / "program", a], capture_output=True, text=True, timeout=seconds)
            except subprocess.TimeoutExpired:
                return f"{way}: the compiler does not end", want
            if built.returncode:
                return f"{way}: {(built.stdout + built.stderr)[:1800]}", want
            got = outcome([place / "program"], seconds)
        if got != want:
            return f"{way} gives\n{got}\nand Rust\n{want}", want
    return None, want


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--opc", default=str(ROOT / "compiler/target/release/opc"))
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--count", type=int, default=20)
    p.add_argument("--functions", type=int, default=9)
    p.add_argument("--seconds", type=int, default=60)
    p.add_argument("--ways", default=",".join(WAYS))
    p.add_argument("--keep", help="where programs with a difference go")
    a = p.parse_args()
    wrong = traps = 0
    for k in range(a.count):
        seed = a.seed * 100_000 + k
        program = Program(seed, a.functions)
        with tempfile.TemporaryDirectory() as folder:
            problem, want = run(program, a.opc, Path(folder), a.ways.split(","), a.seconds)
            traps += "trap" in want
            if problem:
                wrong += 1
                print(f"program {seed}: {problem}\n", flush=True)
                if a.keep:
                    shutil.copytree(folder, Path(a.keep) / str(seed), dirs_exist_ok=True)
    print(f"{a.count} programs, {traps} with a trap, {wrong} with a difference")
    sys.exit(wrong > 0)


if __name__ == "__main__":
    main()
