#!/usr/bin/env python3
"""Compares `unicode` with three other sources of Unicode 17: Rust's library for upper and lower case, `regex` for
graphemes, and `unicodedata2` for normal forms.

    PYTHONPATH=DIR python3 tests/tools/characters.py --opc PATH [--seed N] [--count N]

DIR has the packages `regex` 2026.1.15 and `unicodedata2` 17.0.0.
"""

import argparse
import random
import subprocess
import tempfile
from pathlib import Path

import regex
import unicodedata2 as ucd

Opoka = r"""
use std.io;
use unicode;
use unicode.normal;

fn main() effects [alloc, io, trap] {
    let all: String = io.read_text() catch _ => trap("no input");
    for text in all.split('\0') {
        let g: Vec[str] = unicode.graphemes(text).collect();
        let kinds: String = text.chars().map(fn (c: char) -> char {
            let n: u8 = u8.from(unicode.is_alphabetic(c)) + 2 * u8.from(unicode.is_uppercase(c)) + 4 * u8.from(unicode.is_lowercase(c)) + 8 * u8.from(unicode.is_numeric(c));
            return char.from(b'a' + n);
        }).collect();
        let parts: [String; 8] = [unicode.to_uppercase(text), unicode.to_lowercase(text), g.join("\u{1}"), normal.nfc(text), normal.nfd(text), normal.nfkc(text), normal.nfkd(text), kinds];
        for p in parts {
            io.write_all(p.as_bytes()) catch _ => trap("no output");
            io.write_all(b"\0") catch _ => trap("no output");
        }
    }
}
"""

RUST = r"""
use std::io::Read;
fn main() {
    let mut all = String::new();
    std::io::stdin().read_to_string(&mut all).unwrap();
    for t in all.split('\0') {
        let k: String = t.chars().map(|c| (b'a' + c.is_alphabetic() as u8 + 2 * c.is_uppercase() as u8 + 4 * c.is_lowercase() as u8 + 8 * c.is_numeric() as u8) as char).collect();
        print!("{}\0{}\0{k}\0", t.to_uppercase(), t.to_lowercase());
    }
}
"""


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--opc", required=True)
    a.add_argument("--seed", type=int, default=1)
    a.add_argument("--count", type=int, default=40000)
    a = a.parse_args()
    r = random.Random(a.seed)
    chars = [c for c in range(2, 0x110000) if not 0xD800 <= c < 0xE000]
    texts = [chr(c) for c in chars if c < 0x3500 or 0xA000 <= c < 0xABFF or 0xAC00 <= c < 0xAC40 or 0xF900 <= c < 0x20000 or 0x2F800 <= c < 0x2FA20 or c >= 0xE0000 and c < 0xE0200]
    # Characters of each kind that a rule looks at
    pools = [[chr(c) for c in chars if regex.fullmatch(rf"\p{{{p}}}", chr(c))] for p in ("GCB=Extend", "GCB=RI", "GCB=Prepend", "GCB=SpacingMark", "GCB=L", "GCB=V", "GCB=T", "GCB=LV", "Extended_Pictographic", "InCB=Consonant", "InCB=Linker", "InCB=Extend")]
    pools += [["\u200d"], ["\r"], ["\n"], ["\u03a3", "\u03c3"], list("ab 'x."), [chr(c) for c in chars if ucd.combining(chr(c))], [chr(c) for c in chars if ucd.decomposition(chr(c))]]
    for _ in range(a.count):
        some = r.sample(pools, 3)
        texts.append("".join(r.choice(r.choice(some)) for _ in range(r.randrange(1, 9))))
    text = "\0".join(texts).encode()
    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        (d / "u.op").write_text(Opoka, encoding="utf-8")
        (d / "r.rs").write_text(RUST, encoding="utf-8")
        subprocess.run([a.opc, "build", "--release", "-o", d / "u", d / "u.op"], check=True)
        subprocess.run(["rustc", "-O", "-o", d / "r", d / "r.rs"], check=True)
        mine = subprocess.run([d / "u"], input=text, capture_output=True, check=True).stdout.decode().split("\0")
        rust = subprocess.run([d / "r"], input=text, capture_output=True, check=True).stdout.decode().split("\0")
    names = ["upper case", "lower case", "graphemes", "NFC", "NFD", "NFKC", "NFKD", "kinds"]
    wrong = dict.fromkeys(names, 0)
    for i, t in enumerate(texts):
        want = [rust[3 * i], rust[3 * i + 1], "\1".join(regex.findall(r"\X", t)), *(ucd.normalize(n, t) for n in names[3:7]), rust[3 * i + 2]]
        for n, got, w in zip(names, mine[8 * i:8 * i + 8], want):
            if got != w:
                wrong[n] += 1
                if wrong[n] < 4:
                    print(f"{n} of {ascii(t)}: {ascii(got)}, and {ascii(w)} is right")
    print(f"{len(texts)} texts, wrong: {({k: v for k, v in wrong.items() if v}) or 'none'}")
    raise SystemExit(any(wrong.values()))


main()
