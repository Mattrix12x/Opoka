#!/usr/bin/env python3
"""Writes the tables of the package `unicode`, for Unicode 17.

    PYTHONPATH=DIR python3 tests/tools/unicode_tables.py

DIR has the packages `regex` 2026.1.15 and `unicodedata2` 17.0.0. The case mappings come from Rust's library, which has the
same version (`char::UNICODE_VERSION`).
"""

import subprocess
import tempfile
from pathlib import Path

import regex
import unicodedata2 as ucd

assert ucd.unidata_version == "17.0.0"
OUT = Path(__file__).resolve().parents[2] / "stdlib/unicode/src"
ALL = [c for c in range(0x110000) if not 0xD800 <= c < 0xE000]
TEXT = "".join(map(chr, ALL))

CASES = """fn main() {
    assert_eq!(char::UNICODE_VERSION.0, 17);
    for c in (0..0x110000u32).filter_map(char::from_u32) {
        let show = |x: Vec<char>| x.iter().map(|c| (*c as u32).to_string()).collect::<Vec<_>>().join(",");
        let (u, l) = (c.to_uppercase().collect::<Vec<_>>(), c.to_lowercase().collect::<Vec<_>>());
        if u != [c] || l != [c] {
            println!("{} {} {}", c as u32, show(u), show(l));
        }
    }
}"""


def having(prop):
    return {ord(c) for c in regex.findall(rf"\p{{{prop}}}", TEXT)}


def array(name, kind, values, note=None):
    lines, line = [], "   "
    for v in values:
        word = f" {v},"
        if len(line) + len(word) > 118:
            lines.append(line)
            line = "   "
        line += word
    lines.append(line)
    doc = f"/// {note}\n" if note else ""
    return f"{doc}internal static {name}: [{kind}; {len(values)}] = [\n" + "\n".join(lines) + "\n];\n"


def edges(chars):
    """Where a set begins and ends, again and again."""
    out = []
    for c in sorted(chars):
        if out and out[-1] == c:
            out[-1] = c + 1
        else:
            out += [c, c + 1]
    return out


def runs(value, default):
    """The starts of the ranges with the same value, and the values."""
    starts, values, last = [], [], None
    for c in range(0x110000):
        v = value.get(c, default)
        if v != last:
            starts.append(c)
            values.append(v)
            last = v
    return starts, values


def steps(mapping):
    """Pairs as runs: the first, the last, the step between them, and what is added."""
    out = []
    for c in sorted(mapping):
        d = mapping[c] - c
        if out:
            a, b, step, delta = out[-1]
            if delta == d and (a == b and c - b in (1, 2) or c - b == step):
                out[-1] = (a, c, c - b, delta)
                continue
        out.append((c, c, 1, d))
    return out


def rows(name, kind, values, note):
    body = "".join(f"    ({', '.join(map(str, v))}),\n" for v in values)
    return f"/// {note}\ninternal static {name}: [{kind}; {len(values)}] = [\n{body}];\n"


def properties():
    with tempfile.TemporaryDirectory() as d:
        (Path(d) / "c.rs").write_text(CASES)
        subprocess.run(["rustc", "-o", Path(d) / "c", Path(d) / "c.rs"], check=True)
        cases = subprocess.run([Path(d) / "c"], capture_output=True, text=True, check=True).stdout.split("\n")[:-1]
    upper, lower, upper_long, fold = {}, {}, [], []
    for line in cases:
        c, u, low = line.split()
        c, u, low = int(c), list(map(int, u.split(","))), list(map(int, low.split(",")))
        if len(u) > 1:
            upper_long.append((c, *u, *[0] * (3 - len(u))))
        elif u != [c]:
            upper[c] = u[0]
        if len(low) == 1 and low != [c]:
            lower[c] = low[0]
        else:
            assert len(low) == 1 or c == 0x130
    for c in ALL:
        f = [ord(x) for x in chr(c).casefold()]
        # Python's version is older; what it does not know has no exceptions.
        if f != [lower.get(c, c)] and (f != [c] or chr(c).lower() != chr(c)) and c != 0x130:
            fold.append((c, *f, *[0] * (3 - len(f))))
    kinds = {}
    names = ["CR", "LF", "Control", "Extend", "ZWJ", "Regional_Indicator", "Prepend", "SpacingMark", "L", "V", "T", "LV", "LVT"]
    for i, n in enumerate(names):
        for c in having(f"Grapheme_Cluster_Break={n}"):
            kinds[c] = i + 1
    # What only some rules look at has kinds of its own.
    for i, n in enumerate(["Consonant", "Linker", "Extend"]):
        for c in having(f"InCB={n}"):
            if n != "Extend" or kinds.get(c) == 4:
                assert kinds.get(c, 0) == (0 if n == "Consonant" else 4), (n, hex(c))
                kinds[c] = 15 + i
    for c in having("Extended_Pictographic"):
        assert c not in kinds
        kinds[c] = 14
    kinds = {c: k for c, k in kinds.items() if k not in (12, 13)}
    starts, values = runs(kinds, 0)
    text = '''//! Tables of Unicode 17, written by `tests/tools/unicode_tables.py`.
//!
//! A set of characters is a list of places where it begins and ends, again and again.

'''
    parts = [
        array("ALPHABETIC", "u32", edges(having("Alphabetic"))),
        array("UPPERCASE", "u32", edges(having("Uppercase"))),
        array("LOWERCASE", "u32", edges(having("Lowercase"))),
        array("NUMERIC", "u32", edges(having("N"))),
        array("CASED", "u32", edges(having("Cased")), "Letters that have a case"),
        array("CASE_IGNORABLE", "u32", edges(having("Case_Ignorable")), "What does not count as the end of a word"),
        array("WIDE", "u32", edges(having("East_Asian_Width=W") | having("East_Asian_Width=F")), "What takes two columns in a terminal"),
        array("GRAPHEME_STARTS", "u32", starts, "Where characters with another kind begin, for finding the ends of what people see as one character"),
        array("GRAPHEME_KINDS", "u8", values),
        rows("TO_UPPER", "(u32, u32, u32, i32)", steps(upper), "Runs of characters: the first, the last, the step between them, and what has to be added"),
        rows("TO_LOWER", "(u32, u32, u32, i32)", steps(lower), "The same for lower case"),
        rows("TO_UPPER_LONG", "(u32, u32, u32, u32)", upper_long, "Characters that become two or three others"),
        rows("FOLD", "(u32, u32, u32, u32)", fold, "Where comparing without case needs something else than lower case"),
    ]
    (OUT / "tables.op").write_text(text + "\n".join(parts), encoding="utf-8")


def forms():
    def full(c, compatible):
        d = ucd.decomposition(chr(c))
        if not d or d.startswith("<") and not compatible:
            return [c]
        return [y for x in d.split() if not x.startswith("<") for y in full(int(x, 16), compatible)]

    def ordered(x):
        return [ord(c) for c in ucd.normalize("NFD", "".join(map(chr, x)))]

    def table(name, entries):
        at, data = [0], []
        for c in sorted(entries):
            data += entries[c]
            at.append(len(data))
        return [array(name, "u32", sorted(entries)), array(f"{name}_AT", "u16", at), array(f"{name}_DATA", "u32", data)]

    plain = {c: ordered(full(c, False)) for c in ALL if full(c, False) != [c]}
    wide = {c: ordered(full(c, True)) for c in ALL if full(c, True) not in ([c], full(c, False))}
    pairs = []
    for c in ALL:
        d = ucd.decomposition(chr(c)).split()
        if len(d) == 2 and not d[0].startswith("<"):
            a, b = int(d[0], 16), int(d[1], 16)
            if ucd.normalize("NFC", chr(a) + chr(b)) == chr(c):
                pairs.append((a, b, c))
    starts, values = runs({c: ucd.combining(chr(c)) for c in ALL}, 0)
    text = '''//! Tables of Unicode 17 for the normal forms, written by `tests/tools/unicode_tables.py`.
//!
//! `X[i]` is a character, and `X_DATA[X_AT[i]]` up to `X_DATA[X_AT[i + 1]]` is what it is made of.

'''
    parts = [
        *table("CANONICAL", plain), *table("COMPATIBLE", wide),
        rows("PAIRS", "(u32, u32, u32)", sorted(pairs), "Two characters and the one that they become"),
        array("CLASS_STARTS", "u32", starts, "Where characters with another combining class begin"), array("CLASSES", "u8", values),
    ]
    (OUT / "tables_nf.op").write_text(text + "\n".join(parts), encoding="utf-8")


properties()
forms()
