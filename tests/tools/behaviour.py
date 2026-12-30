#!/usr/bin/env python3
"""Compares what random programs do in Opoka and in Rust.

    behaviour.py --opc PATH [--seed N] [--count N] [--rounds N] [--target NAME] [--pauses] [--keep DIR]

The functions come from `borrows.py`, here with destructors, and only those that both languages accept are
used. Every value that is read, changed or destroyed goes into a checksum, in order. The programs run in
Opoka's interpreter, as Opoka's native code with and without the optimiser, and as Rust. All have to print
the same, so this checks where destructors run (MEM-7, MEM-8), the order of evaluation (TYP-4), the
generated code and the optimiser. The interpreter also notices every access to memory that is not there.

With `--pauses`, the functions in Opoka can pause, and do so in many places (CON-10). An executor runs them. They
still have to do the same as the functions in Rust, which know nothing of that.
"""
import argparse
import os
import random
import re
import shutil
import subprocess
import tempfile

import borrows

OPOKA_STATE = """use core.sync.Atomic;
use core.sync.Ordering;
use std.io;

static STATE: Atomic[u64] = Atomic.new(0);
static RANDOM: Atomic[u64] = Atomic.new(0);
static LEFT: Atomic[u32] = Atomic.new(0);
static ALIVE: Atomic[u32] = Atomic.new(0);

fn note(n: u32) effects [] {
    let s: u64 = STATE.load(Ordering.relaxed);
    STATE.store(s.wrapping_mul(1099511628211).wrapping_add(u64.from(n)).wrapping_add(1), Ordering.relaxed);
}

fn begin(seed: u32) effects [] {
    STATE.store(14695981039346656037, Ordering.relaxed);
    RANDOM.store(u64.from(seed), Ordering.relaxed);
    LEFT.store(60, Ordering.relaxed);
    ALIVE.store(0, Ordering.relaxed);
}

fn c() effects [] -> bool {
    if LEFT.load(Ordering.relaxed) == 0 {
        return false;
    }
    let _ = LEFT.fetch_sub_wrapping(1, Ordering.relaxed);
    let r: u64 = RANDOM.load(Ordering.relaxed).wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    RANDOM.store(r, Ordering.relaxed);
    return ((r >> 40) & 3) != 0;
}

fn s(a: u32, b: u32) effects [] -> S {
    let _ = ALIVE.fetch_add_wrapping(1, Ordering.relaxed);
    return S(a: a, b: b);
}

fn d(a: u32) effects [] -> D {
    let _ = ALIVE.fetch_add_wrapping(1, Ordering.relaxed);
    return D(a: a);
}

impl Drop for S {
    fn drop(&mut self) effects [] {
        let _ = ALIVE.fetch_sub_wrapping(1, Ordering.relaxed);
        note(self.a);
        note(self.b);
        self.a = 99;
    }
}

"""

RUST_STATE = """use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
static STATE: AtomicU64 = AtomicU64::new(0);
static RANDOM: AtomicU64 = AtomicU64::new(0);
static LEFT: AtomicU32 = AtomicU32::new(0);
static ALIVE: AtomicU32 = AtomicU32::new(0);
fn note(n: u32) {
    let s = STATE.load(Relaxed);
    STATE.store(s.wrapping_mul(1099511628211).wrapping_add(n as u64).wrapping_add(1), Relaxed);
}
fn begin(seed: u32) {
    STATE.store(14695981039346656037, Relaxed);
    RANDOM.store(seed as u64, Relaxed);
    LEFT.store(60, Relaxed);
    ALIVE.store(0, Relaxed);
}
fn c() -> bool {
    if LEFT.load(Relaxed) == 0 { return false; }
    LEFT.fetch_sub(1, Relaxed);
    let r = RANDOM.load(Relaxed).wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    RANDOM.store(r, Relaxed);
    (r >> 40) & 3 != 0
}
fn s(a: u32, b: u32) -> S { ALIVE.fetch_add(1, Relaxed); S { a, b } }
fn d(a: u32) -> D { ALIVE.fetch_add(1, Relaxed); D { a } }
impl Drop for S {
    fn drop(&mut self) { ALIVE.fetch_sub(1, Relaxed); note(self.a); note(self.b); self.a = 99; }
}
"""

# What the functions that do nothing in `borrows.py` do here, the same in both languages.
READ_S = "note(x.a); note(x.b);"
BUMP = "note({0}a); {0}a = {0}a.wrapping_mul(3).wrapping_add(1); {0}b = {0}b.wrapping_add({0}a);"
BODIES = {
    "use_i": "note(x);", "use_s": READ_S, "use_r": "note(x.r.b);", "use_t": "note(x.1); note(x.0.a);", "bump": BUMP.format("x."), "bump_i": "note(*x); *x = (*x).wrapping_mul(5);",
    "bump_r": "note(x.r.a);", "bump_w": BUMP.format("x.w."), "take_s": "note(7);", "take_d": "note(8);", "take_r": "note(x.r.a);", "take_w": BUMP.format("x.w."), "take_n": "note(9);",
    "use_v": ("for y in x { note(y.a); }",) * 2, "fill": ("for y in x { y.a = y.a.wrapping_add(1); note(y.b); }",) * 2,
    "use_o": ("match x { Option.some(y) => { note(y.a); } Option.none => { note(3); } }", "match x { Some(y) => { note(y.a); } None => { note(3); } }"),
    "take_o": ("match x { Option.some(y) => { y.a = y.a.wrapping_add(4); } Option.none => { note(4); } }", "match x { Some(y) => { y.a = y.a.wrapping_add(4); } None => { note(4); } }"),
    "take_q": ("match x { Option.some(y) => { note(y.b); } Option.none => { note(5); } }", "match x { Some(y) => { note(y.b); } None => { note(5); } }"),
    "use_ss": "note(x.a);", "use_l": ("for y in x.span() { note(y.a); }", "for y in x { note(y.a); }"), "bump_l": ("let _ = x.pop();", "x.pop();"),
    "use_ll": ("for y in x.span() { for z in y.span() { note(z.b); } }", "for y in x { for z in y { note(z.b); } }"),
    "take_l": "for y in x { note(y.a); }", "take_ll": "for y in x { for z in y { note(z.a); } }", "take_lm": "for y in x { y.a = y.a.wrapping_add(6); note(y.a); }",
    "take_ln": "for y in x { note(y.r.b); }",
}


def alive():
    """The two preludes with functions and destructors that do something."""
    a = re.sub(r"fn c\(\) effects.*?\n}\n\n", "", borrows.Opoka, flags=re.S)
    b = borrows.RUST.replace("fn c() -> bool { true }\n", "")
    for name, body in BODIES.items():
        x, y = (body, body) if isinstance(body, str) else body
        a, n = re.subn(rf"(fn {name}\(x: .*?\) effects \[.*?\] {{)\n}}", lambda m: f"{m.group(1)}\n    {x}\n}}", a)
        b, k = re.subn(rf"(fn {name}\(x: .*?\) {{)}}", lambda m: f"{m.group(1)} {y} }}", b)
        assert n == k == 1, name
    a, n = re.subn(r"(fn exchange\[.*?{)\n}", r"\1\n    core.mem.swap(a, b);\n}", a)
    b, k = re.subn(r"(fn exchange<.*?{)}", r"\1 std::mem::swap(a, b); }", b)
    assert n == k == 1
    drops = {"D": "let _ = ALIVE.fetch_sub_wrapping(1, Ordering.relaxed); note(self.a);", "N": "note(self.r.a);"}
    for t, body in drops.items():
        a, n = re.subn(rf"(impl Drop for {t} {{\n    fn drop\(&mut self\) effects \[\] {{)\n", lambda m: f"{m.group(1)}\n        {body}\n", a)
        inside = body.replace("let _ = ALIVE.fetch_sub_wrapping(1, Ordering.relaxed)", "ALIVE.fetch_sub(1, Relaxed)")
        b, k = re.subn(rf"(Drop for {t}(?:<'a>)? {{ fn drop\(&mut self\) {{)}}", lambda m: f"{m.group(1)} {inside} }}", b)
        assert n == k == 1, t
    head, rest = b.split("\n", 1)
    return OPOKA_STATE + a, head + "\n" + RUST_STATE + rest


def values(text, of_rust):
    """`S(a: 1, b: 2)` as a call that counts the values."""
    if of_rust:
        text = re.sub(r"\bS \{ a: (\d+), b: (\d+) \}", r"s(\1, \2)", text)
        return re.sub(r"\bD \{ a: (\d+) \}", r"d(\1)", text)
    text = re.sub(r"\bS\(a: (\d+), b: (\d+)\)", r"s(\1, \2)", text)
    return re.sub(r"\bD\(a: (\d+)\)", r"d(\1)", text)


# How to make and use the extra parameter of a signature, by its type; and what to do with a result.
EXTRA = {
    None: ("", "", ""), "&mR": ("var r: R = R(r: &x);", "&mut r", "take_r(r);"), "&R": ("let r: R = R(r: &x);", "&r", "take_r(r);"), "R": ("let r: R = R(r: &x);", "r", ""),
    "&mW": ("var w: W = W(w: &mut y);", "&mut w", "take_w(w);"), "W": ("let w: W = W(w: &mut y);", "w", ""),
}
RESULT = {None: "{};", "&S": "use_s({});", "&mS": "bump({});", "R": "take_r({});"}


def caller(k, gen):
    """The lines that call function `k`, in both languages."""
    make, use, end = EXTRA[gen.extra]
    call = RESULT[gen.result].replace("{}", f"f{k}(&x, &mut z, s(5, 6){', ' + use if use else ''})")
    a = ["let x: S = s(1, 2);", "var y: S = s(3, 4);", "var z: S = s(7, 8);", make, call, end, "use_s(&y);", "use_s(&z);"]
    b = [re.sub(r"\b(let|var) (\w+): \w+ =", lambda m: f"let {'mut ' if m.group(1) == 'var' else ''}{m.group(2)} =", x) for x in a]
    b = [re.sub(r"\b([RW])\((\w): (&(?:mut )?\w)\)", r"\1 { \2: \3 }", x) for x in b]
    body = lambda lines: "\n".join(f"    {x}" for x in lines if x)
    return f"fn r{k}() effects [alloc, trap] {{\n    begin({k});\n{body(a)}\n}}\n", f"fn r{k}() {{\n    begin({k});\n{body(b)}\n}}\n"


# The functions of the prelude that can pause, with `--pauses`.
SLOW = "use_i use_s use_r use_o use_t bump bump_i bump_r bump_w take_s take_d take_r take_w take_n take_o take_q pick either field part held inner put last_of list".split()
PAUSE = "await task.yield_now();"


def awaited(text, names):
    """Marks every call of one of the functions."""
    out, k = "", 0
    for m in re.finditer(rf"(?<![\w.])(?:{'|'.join(names)})\(", text):
        if m.start() < k or text[: m.start()].endswith("fn "):
            continue
        depth, end = 1, m.end()
        while depth:
            depth += {"(": 1, ")": -1}.get(text[end], 0)
            end += 1
        out += text[k : m.start()] + "(await " + m.group(0) + awaited(text[m.end() : end - 1], names) + "))"
        k = end
    return out + text[k:]


def pausing(text, rng, names, often):
    """A function that does the same, and pauses before some of its statements."""
    lines = text.rstrip("\n").split("\n")
    lines[0] = re.sub(r"effects \[(.*?)\]", lambda m: f"effects [{', '.join(sorted([x for x in m.group(1).split(', ') if x] + ['suspend']))}]", lines[0], count=1)
    out = [lines[0]]
    for before, line in zip(lines, lines[1:]):
        done = re.search(r"\b(return|break|continue)\b[^{}]*;$", before.strip()) and not before.strip().startswith("if ")
        # No statement can stand in front of an arm of a `match`, or behind the last one.
        arms = "=>" in line or re.match(r"\s*match\b", before) or before.strip().endswith("}") and line.strip().startswith("}")
        if before.rstrip().endswith((";", "{", "}")) and not done and not arms and rng.random() < often:
            out.append(re.match(r"\s*", line).group(0) + PAUSE)
        out.append(awaited(line, names))
    return "\n".join(out) + "\n"


def slow_prelude(text, rng):
    """The prelude, whose functions pause too."""
    for name in SLOW:
        text, n = re.subn(rf"^fn {name}\b.*?\n}}\n", lambda m: pausing(m.group(0), rng, SLOW, 0.7), text, flags=re.S | re.M)
        assert n == 1, name
    return text.replace("use std.io;\n", "use std.io;\nuse std.task;\n", 1)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--opc", required=True)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--count", type=int, default=400, help="functions in a round")
    p.add_argument("--rounds", type=int, default=5)
    p.add_argument("--target", action="append", default=[], help="also make code for this machine, such as aarch64-linux, and run it in QEMU")
    p.add_argument("--pauses", action="store_true", help="let the functions in Opoka pause and go on")
    p.add_argument("--keep", help="a directory for the programs of a round with a difference")
    args = p.parse_args()
    opoka_prelude, rust_prelude = alive()
    ran = different = 0
    with tempfile.TemporaryDirectory() as d:
        paths = {x: os.path.join(d, x) for x in ("t.op", "t.rs", "t-opoka", "t-rust")}
        env = {**os.environ, "OPC_CACHE": "off"}

        def run(*command):
            r = subprocess.run(command, capture_output=True, text=True, env=env)
            return r.returncode, r.stdout, r.stderr

        def refused(kind, texts):
            return borrows.verdicts(texts, opoka_prelude if kind == "op" else rust_prelude, borrows.checker(kind, args.opc, d))

        for k in range(args.rounds):
            rng = random.Random(args.seed * 1000 + k + 500)
            made = []
            for i in range(args.count):
                g = borrows.Gen(rng, False)
                x, y = g.function(f"f{i}", rng.choice([4, 6, 8, 10, 14]))
                made.append((i, g, values(x, False), values(y, True)))
            bad = set(refused("op", [(f"f{i}", x) for i, _, x, _ in made])) | set(refused("rs", [(f"f{i}", y) for i, _, _, y in made]))
            good = [m for m in made if f"f{m[0]}" not in bad]
            calls = [caller(i, g) for i, g, _, _ in good]
            line = 'io.println(f"f{0}: {{STATE.load(Ordering.relaxed)}} {{ALIVE.load(Ordering.relaxed)}}");'
            b = rust_prelude + "\n".join(y for _, _, _, y in good) + "\n" + "\n".join(y for _, y in calls)
            b += "\nfn main() {\n    std::panic::set_hook(Box::new(|_| {}));\n" + "".join(
                f'    if std::panic::catch_unwind(r{i}).is_ok() {{ println!("f{i}: {{}} {{}}", STATE.load(Relaxed), ALIVE.load(Relaxed)); }}\n' for i, *_ in good) + "}\n"
            open(paths["t.rs"], "w").write(b)
            code, _, err = run("rustc", "--edition=2021", "-O", "-o", paths["t-rust"], paths["t.rs"])
            assert code == 0, err[:3000]
            results = {"rust": run(paths["t-rust"])}
            # What panics there traps here, and that would be the end of the program: these functions are left out.
            fine = {x.split(":")[0] for x in results["rust"][1].splitlines()}
            calls = [c for c, (i, *_) in zip(calls, good) if f"f{i}" in fine]
            good = [m for m in good if f"f{m[0]}" in fine]
            ran += len(good)
            if args.pauses:
                own = [f"f{i}" for i, *_ in good]
                a = slow_prelude(opoka_prelude, rng) + "\n".join(pausing(x, rng, SLOW, 0.4) for _, _, x, _ in good) + "\n" + "\n".join(pausing(x, rng, SLOW + own, 0.3) for x, _ in calls)
                body = "".join(f"        await r{i}();\n        {line.format(i)}\n" for i, *_ in good)
                a += f"\nfn main() effects [alloc, block, io, trap] {{\n    task.run(fn () effects [alloc, io, suspend, trap] {{\n{body}    }});\n}}\n"
            else:
                a = opoka_prelude + "\n".join(x for _, _, x, _ in good) + "\n" + "\n".join(x for x, _ in calls)
                a += "\nfn main() effects [alloc, io, trap] {\n" + "".join(f"    r{i}();\n    {line.format(i)}\n" for i, *_ in good) + "}\n"
            open(paths["t.op"], "w").write(a)
            results["interpreter"] = run(args.opc, "run", paths["t.op"])
            ways = {"native": []}
            for backend in ("cranelift", "llvm") if shutil.which("clang") else ("cranelift",):
                ways["optimised, " + backend] = ["--release", "--backend", backend]
            for target in [None, *args.target]:
                arch = (target or "").split("-")[0]
                emulator = [f"qemu-{arch}", "-L", f"/usr/{arch}-linux-gnu"] if target else []
                for way, options in ways.items():
                    options = [*options, *(["--target", target] if target else [])]
                    code, out, err = run(args.opc, "build", *options, "-o", paths["t-opoka"], paths["t.op"])
                    assert code == 0, (out + err)[:3000]
                    results[way + (f" for {target}" if target else "")] = run(*emulator, paths["t-opoka"])
            want = results["rust"][1].splitlines()
            assert len(want) == len(good), results["rust"][2][:2000]
            for how in [r for r in results if r != "rust"]:
                got = results[how][1].splitlines()
                wrong = [(x, y) for x, y in zip(want, got) if x != y]
                if len(got) != len(want) or wrong or results[how][0] != 0:
                    different += max(1, len(wrong))
                    print(f"seed {args.seed}, round {k}, {how}: {len(got)} of {len(want)} lines, {len(wrong)} differ; first: {wrong[:1] or results[how][2][:600]}")
                    if wrong:
                        name = wrong[0][0].split(":")[0]
                        print(next(x for i, _, x, _ in good if f"f{i}" == name), next(x for (i, *_), (x, _) in zip(good, calls) if f"f{i}" == name))
                    if args.keep:
                        os.makedirs(args.keep, exist_ok=True)
                        for name, text in (("t.op", a), ("t.rs", b)):
                            open(os.path.join(args.keep, name), "w").write(text)
    print(f"functions that ran: {ran}, differences: {different}")
    return 1 if different else 0


if __name__ == "__main__":
    raise SystemExit(main())
