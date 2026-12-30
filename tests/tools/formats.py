#!/usr/bin/env python3
"""Compares `json` with Python's module on random documents, right ones and broken ones.

    python3 tests/tools/formats.py --opc PATH [--seed N] [--count N]
"""

import argparse
import json
import random
import subprocess
import tempfile
from pathlib import Path

Opoka = r"""
use json;
use std.io;

fn main() effects [alloc, io, trap] {
    let all: String = io.read_text() catch _ => trap("no input");
    for text in all.split('\0') {
        let value: json.Value = json.from_str(text) catch _ {
            io.println("refused");
            continue;
        };
        let plain: String = json.to_string(&value);
        let again: json.Value = json.from_str(json.to_string_pretty(&value).as_str()) catch _ => trap("its own text");
        assert(again == value and String.format(f"{value}") == plain);
        io.println(plain.as_str());
    }
}
"""


def value(r, depth=0):
    kind = r.randrange(9 if depth < 4 else 7)
    if kind == 0:
        return r.choice([None, True, False])
    if kind == 1:
        return r.choice([0, -1, r.randrange(-100, 100), r.randrange(-(2**63), 2**64), r.randrange(10**30)])
    if kind in (2, 3):
        return r.choice([0.5, -0.0, 1e300, 1.5e-9, r.uniform(-1e6, 1e6), 10.0 ** r.randrange(-300, 300)])
    if kind < 7:
        return "".join(r.choice(['a', 'ż', '"', '\\', '\n', '\x01', '€', '😀', '/', ' ', '\x7f', '{', '9']) for _ in range(r.randrange(8)))
    if kind == 7:
        return [value(r, depth + 1) for _ in range(r.randrange(5))]
    return {value_text(r): value(r, depth + 1) for _ in range(r.randrange(5))}


def value_text(r):
    return "".join(r.choice('abcż"\\\t') for _ in range(r.randrange(5)))


def broken(r, text):
    """The text with a small change."""
    text = list(text)
    for _ in range(r.randrange(1, 3)):
        i = r.randrange(len(text) + 1)
        what = r.randrange(3)
        if what == 0 and i < len(text):
            del text[i]
        elif what == 1:
            text.insert(i, r.choice('0123456789.eE+-,:[]{}"\\ntfu \n'))
        elif i < len(text):
            text[i] = r.choice('019.e-,:[]{}"\\ntu ')
    return "".join(text)


def lone(x):
    """Whether half of a character is somewhere, which Python lets pass."""
    if isinstance(x, str):
        return any("\ud800" <= c <= "\udfff" for c in x)
    if isinstance(x, list):
        return any(map(lone, x))
    return isinstance(x, dict) and any(lone(k) or lone(v) for k, v in x.items())


def refuse(word):
    raise ValueError(word)


def same(a, b):
    if isinstance(a, float) or isinstance(b, float):
        return float(a) == float(b)
    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(map(same, a, b))
    if isinstance(a, dict) and isinstance(b, dict):
        return list(a) == list(b) and all(same(a[k], b[k]) for k in a)
    return type(a) is type(b) and a == b


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--opc", required=True)
    a.add_argument("--seed", type=int, default=1)
    a.add_argument("--count", type=int, default=20000)
    a = a.parse_args()
    r = random.Random(a.seed)
    texts = []
    for _ in range(a.count):
        text = json.dumps(value(r), ensure_ascii=r.random() < 0.5, indent=r.choice([None, None, 1]))
        texts.append(broken(r, text) if r.random() < 0.6 else text)
    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        (d / "j.op").write_text(Opoka, encoding="utf-8")
        subprocess.run([a.opc, "build", "--release", "-o", d / "j", d / "j.op"], check=True)
        out = subprocess.run([d / "j"], input="\0".join(texts).encode(), capture_output=True, check=True).stdout.decode().split("\n")
    wrong = right = refused = 0
    for text, line in zip(texts, out):
        try:
            want = json.loads(text, parse_constant=refuse)
        except (ValueError, RecursionError):
            want = refuse
        if want is not refuse and (lone(want) or "Infinity" in json.dumps(want)):
            continue
        ok = line == "refused" if want is refuse else line != "refused" and same(json.loads(line), want)
        refused += want is refuse
        right += ok
        if not ok:
            wrong += 1
            if wrong < 10:
                print(f"{text!r}: {line!r}")
    print(f"{right} right, of which {refused} refused; {wrong} wrong")
    raise SystemExit(bool(wrong) or len(out) < len(texts))


main()
