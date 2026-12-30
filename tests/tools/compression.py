#!/usr/bin/env python3
"""Compares `compress` with zlib: what one of them has compressed, the other one decompresses, and both refuse the same
damaged data.

    python3 tests/tools/compression.py --opc PATH [--seed N] [--count N]
"""

import argparse
import gzip
import random
import struct
import subprocess
import tempfile
import zlib
from pathlib import Path

Opoka = r"""
use compress.deflate;
use compress.gzip;
use compress.zlib;
use std.io;

fn number(b: Span[u8]) effects [trap] -> usize {
    return usize.from(u32.from_le_bytes([b[0], b[1], b[2], b[3]]));
}

fn main() effects [alloc, io, trap] {
    let all: Vec[u8] = io.read_all() catch _ => trap("no input");
    var rest: Span[u8] = all.span();
    var out: Vec[u8] = Vec.new();
    while not rest.is_empty() {
        let (what, level, n) = (rest[0], u32.from(rest[1]), number(rest[2..6]));
        let data: Span[u8] = rest[6..6 + n];
        rest = rest[6 + n..rest.len()];
        let most: usize = 100_000_000;
        var good: u8 = 1;
        let result: Vec[u8] = match what {
            0 => deflate.compress(data, level),
            1 => zlib.compress(data, level),
            2 => gzip.compress(data, level),
            3 => decode(data, most, &mut good),
            4 => zlib.decompress_at_most(data, most) catch _ => none(&mut good),
            _ => gzip.decompress_at_most(data, most) catch _ => none(&mut good),
        };
        out.push(good);
        out.extend_from_span(u32.truncate(result.len()).to_le_bytes().span());
        out.extend_from_span(result.span());
    }
    io.write_all(out.span()) catch _ => trap("no output");
}

fn none(good: &mut u8) effects [] -> Vec[u8] {
    *good = 0;
    return Vec.new();
}

fn decode(data: Span[u8], most: usize, good: &mut u8) effects [alloc, trap] -> Vec[u8] {
    let (out, _) = deflate.decompress_at_most(data, most) catch _ => return none(good);
    return out;
}
"""


def sample(r):
    n = r.choice([0, 1, 2, 3, 10, 100, 1000, 40000, 100000, 300000])
    n = r.randrange(n + 1)
    kind = r.randrange(6)
    if kind == 0:
        return r.randbytes(n)
    if kind == 1:
        return bytes([r.randrange(256)]) * n
    if kind == 2:
        return bytes(r.choices(b"abcd", k=n))
    if kind == 3:
        words = [r.randbytes(r.randrange(1, 40)) for _ in range(50)]
        return b"".join(r.choices(words, k=n // 20 + 1))[:n]
    if kind == 4:
        return bytes(r.choices(range(256), weights=[2.0 ** -(i / 7) for i in range(256)], k=n))
    source = Path(__file__).read_bytes() * 30
    at = r.randrange(len(source))
    return source[at:at + n]


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--opc", required=True)
    a.add_argument("--seed", type=int, default=1)
    a.add_argument("--count", type=int, default=400)
    a = a.parse_args()
    r = random.Random(a.seed)
    jobs = []
    for _ in range(a.count):
        data = sample(r)
        jobs.append((r.randrange(3), r.randrange(10), data, data))
        wbits = r.choice([-15, 15, 31, -9, 9])
        c = zlib.compressobj(r.randrange(10), zlib.DEFLATED, wbits, r.randrange(1, 10), r.choice([0, 0, 1, 2, 3, 4]))
        packed = c.compress(data[: len(data) // 2]) + (c.flush(zlib.Z_FULL_FLUSH) if r.random() < 0.3 else b"") + c.compress(data[len(data) // 2:]) + c.flush()
        what = 3 if wbits < 0 else 5 if wbits > 15 else 4
        jobs.append((what, 0, packed, data))
        broken = bytearray(packed)
        for _ in range(r.randrange(1, 4)):
            if broken:
                broken[r.randrange(len(broken))] = r.randrange(256)
        if r.random() < 0.3:
            broken = broken[: r.randrange(len(broken) + 1)]
        jobs.append((what, 0, bytes(broken), None))
    text = b"".join(bytes([w, level]) + struct.pack("<I", len(d)) + d for w, level, d, _ in jobs)
    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        (d / "c.op").write_text(Opoka, encoding="utf-8")
        subprocess.run([a.opc, "build", "--release", "-o", d / "c", d / "c.op"], check=True)
        done = subprocess.run([d / "c"], input=text, capture_output=True)
        out = done.stdout
        if done.returncode:
            raise SystemExit(done.stderr.decode())
    at = wrong = refused = 0
    mine = theirs = 0
    for what, level, data, want in jobs:
        good, n = out[at], struct.unpack("<I", out[at + 1:at + 5])[0]
        got = out[at + 5:at + 5 + n]
        at += 5 + n
        bits = {0: -15, 1: 15, 2: 31, 3: -15, 4: 15, 5: 31}[what]
        if what < 3:
            ok = zlib.decompress(got, bits) == data and (what != 2 or gzip.decompress(got) == data)
            if level == 6:
                mine += len(got)
                theirs += len(zlib.compress(data, 6)) + {0: -6, 1: 0, 2: 12}[what]
        elif want is not None:
            ok = good == 1 and got == want
        else:
            d = zlib.decompressobj(bits)
            try:
                want = d.decompress(data)
                there = d.eof and (what == 3 or not d.unused_data)
                more = d.eof and what == 5 and d.unused_data
            except zlib.error:
                there, more = False, False
            ok = more or (good == 1 and got == want if there else good == 0) or (what == 4 and d.unused_data)
            refused += good == 0
        if not ok:
            wrong += 1
            print(f"job {what}, level {level}, {len(data)} bytes: good {good}, {len(got)} bytes")
    print(f"{len(jobs)} jobs, {refused} refused, {wrong} wrong; at level 6, {mine} bytes and zlib {theirs}")
    raise SystemExit(bool(wrong))


main()
