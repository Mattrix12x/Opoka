#!/usr/bin/env python3
"""Compares the functions of mathematics with exact results from `mpmath`, on random numbers of all sizes.

    python3 tests/tools/mathematics.py --opc PATH [--seed N] [--count N] [--only NAME]

For each function, it says how far the worst result is off, in units of the last place (0.5 is the best possible), and how
many are not the closest number.
"""

import argparse
import math
import random
import struct
import subprocess
import tempfile
from pathlib import Path

from mpmath import mp, mpf

mp.prec = 1200

ONE = {
    "exp": mp.exp, "exp2": lambda x: mpf(2) ** x, "exp_m1": mp.expm1, "ln": mp.log, "ln_1p": lambda x: mp.log(1 + x),
    "log2": lambda x: mp.log(x) / mp.log(2), "log10": lambda x: mp.log(x) / mp.log(10), "cbrt": lambda x: mp.sign(x) * mp.cbrt(abs(x)),
    "sin": mp.sin, "cos": mp.cos, "tan": mp.tan, "asin": mp.asin, "acos": mp.acos, "atan": mp.atan,
    "sinh": mp.sinh, "cosh": mp.cosh, "tanh": mp.tanh, "asinh": mp.asinh, "acosh": mp.acosh, "atanh": mp.atanh,
}
TWO = {"powf": lambda x, y: x**y, "hypot": lambda x, y: mp.sqrt(x * x + y * y), "atan2": mp.atan2}

Opoka = """
use std.io;

fn main() effects [alloc, io, trap] {
    let all: String = io.read_text() catch _ => trap("no input");
    for line in all.lines() {
        let parts: Vec[str] = line.split(' ').collect();
        let x: f64 = f64.from_bits(parts[1].parse() catch _ => trap("no number"));
        let y: f64 = f64.from_bits(parts[2].parse() catch _ => trap("no number"));
        let (u, v) = (f32.round_from(x), f32.round_from(y));
        match parts[0] {
%s
            _ => trap("no function"),
        }
    }
}
"""


def bits(x):
    return struct.unpack("<Q", struct.pack("<d", x))[0]


def number(b):
    return struct.unpack("<d", struct.pack("<Q", b))[0]


def number32(b):
    return struct.unpack("<f", struct.pack("<I", b))[0]


def pick(r, name):
    """A number for which the function is mostly defined and not simple."""
    kind = r.randrange(6)
    x = {
        0: lambda: r.uniform(-1, 1), 1: lambda: r.uniform(-30, 30), 2: lambda: r.uniform(-750, 750), 3: lambda: number(r.getrandbits(64)),
        4: lambda: math.ldexp(r.uniform(1, 2), r.randrange(-60, 60)) * r.choice([1, -1]), 5: lambda: float(r.randrange(-1000, 1000)) / r.choice([1, 2, 8, 10]),
    }[kind]()
    if x != x or math.isinf(x):
        return 1.5
    if name in ("ln", "log2", "log10", "powf"):
        x = abs(x) or 1.0
        if r.random() < 0.3:
            x = 1 + r.uniform(-1, 1) * 2.0 ** -r.randrange(50)
    if name in ("asin", "acos", "atanh"):
        x = math.copysign(math.fmod(abs(x), 1), x)
    if name == "ln_1p" and x <= -1:
        x = -math.fmod(abs(x), 1)
    if name == "acosh":
        x = max(abs(x), 1 / max(abs(x), 1e-300)) if x else 1.0
        x = min(x, 1e300)
    if name in ("sin", "cos", "tan") and r.random() < 0.3:
        # Close to a multiple of a quarter turn
        x = float(r.randrange(1, 10 ** r.randrange(1, 17)) * (mp.pi / 2)) * (1 + r.choice([0, 0, 1, -1]) * 2.0**-52)
    return x


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--opc", required=True)
    a.add_argument("--seed", type=int, default=1)
    a.add_argument("--count", type=int, default=2000)
    a.add_argument("--only")
    a = a.parse_args()
    r = random.Random(a.seed)
    cases = []
    for name in [n for n in [*ONE, *TWO] if a.only in (None, n)]:
        for _ in range(a.count):
            x, y = pick(r, name), pick(r, "sin")
            if name == "powf" and x != 1:
                # Such a power that the result is a number
                y = min(max(y, -1e6), 1e6)
                y = y if abs(y * math.log(x)) < 740 else r.uniform(-740, 740) / math.log(x)
            if name == "hypot" and r.random() < 0.7:
                y = x * r.uniform(-4, 4)
            cases.append((name, x, y))
    arms = [f'            "{n}" => io.println(f"{{x.{n}().to_bits()}} {{u.{n}().to_bits()}}"),' for n in ONE]
    arms += [f'            "{n}" => io.println(f"{{x.{n}(y).to_bits()}} {{u.{n}(v).to_bits()}}"),' for n in TWO]
    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        (d / "m.op").write_text(Opoka % "\n".join(arms), encoding="utf-8")
        subprocess.run([a.opc, "build", "--release", "-o", d / "m", d / "m.op"], check=True)
        text = "".join(f"{n} {bits(x)} {bits(y)}\n" for n, x, y in cases)
        out = subprocess.run([d / "m"], input=text, capture_output=True, text=True, check=True).stdout.split("\n")
    worst = {}
    for (name, x, y), line in zip(cases, out):
        wide, narrow = line.split()
        for size, got, p, q in ((64, number(int(wide)), x, y), (32, number32(int(narrow)), *(to32(v) for v in (x, y)))):
            if math.isinf(p) or math.isinf(q) or name == "atan2" and p == 0:
                continue
            try:
                exact = ONE[name](mpf(p)) if name in ONE else TWO[name](mpf(p), mpf(q))
            except (ZeroDivisionError, ValueError):
                continue
            if isinstance(exact, mp.mpc) or mp.isinf(exact) or mp.isnan(exact):
                continue
            off = distance(got, exact, size)
            best = worst.setdefault((name, size), [0, None, 0, 0])
            best[2] += 1
            best[3] += off > 0.5
            if off > best[0]:
                best[0], best[1] = off, (p, q, got)
    bad = False
    for (name, size), (off, at, n, wrong) in worst.items():
        bad |= off >= 1
        print(f"{name:7} f{size}: at most {off:.3f} off, {wrong} of {n} not the closest{'' if off < 0.52 else f', worst for {at}'}")
    raise SystemExit(bad)


def to32(x):
    try:
        return struct.unpack("<f", struct.pack("<f", x))[0]
    except OverflowError:
        return math.inf


def distance(got, exact, size):
    """How far a result is off, in units of the last place of the exact one."""
    digits, least, most = (53, -1074, 1024) if size == 64 else (24, -149, 128)
    if exact == 0:
        return 0 if got == 0 else 1e9
    e = max(mp.frexp(exact)[1] - digits, least)
    if math.isinf(got):
        # Too large is right from half a unit above the largest number on
        return 0 if abs(exact) >= mpf(2) ** most - mpf(2) ** (most - digits - 1) and (got > 0) == (exact > 0) else 1e9
    if got != got:
        return 1e9
    return float(abs(mpf(got) - exact) / mpf(2) ** e)


main()
