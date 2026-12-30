#!/usr/bin/env python3
"""Compares `parse.csv`, `alloc.encoding`, `core.date` and `core.net` with Python's modules on random texts, right and wrong ones.

    python3 tests/tools/texts.py --opc PATH [--seed N] [--count N]
"""

import argparse
import base64
import csv
import datetime
import io
import ipaddress
import random
import re
import subprocess
import sys
import tempfile
from pathlib import Path

Opoka = r"""
use alloc.encoding;
use core.date.DateTime;
use core.net.IpAddr;
use core.time.Duration;
use parse.csv;
use std.io;

fn table(text: str) effects [alloc, trap] -> String {
    let rows: Vec[Vec[String]] = csv.read(text, ',') catch _ => return String.from("refused");
    var out: String = String.new();
    for row in &rows {
        let views: Vec[str] = row.iter().map(String.as_str).collect();
        csv.write_row(&mut out, views.span(), ',');
    }
    assert((csv.read(out.as_str(), ',') catch _ => trap("its own text")) == rows);
    return out;
}

fn bytes(text: str) effects [alloc, trap] -> String {
    let b: Span[u8] = text.as_bytes();
    let (hex, plain, url) = (encoding.hex(b), encoding.base64(b), encoding.base64_url(b));
    for t in [&plain, &url] {
        assert((encoding.from_base64(t.as_str()) catch _ => trap("its own text")).span() == b);
    }
    assert((encoding.from_hex(hex.as_str()) catch _ => trap("its own text")).span() == b);
    return String.format(f"{hex} {plain} {url}");
}

fn decoded(text: str) effects [alloc, trap] -> String {
    return encoding.hex((encoding.from_base64(text) catch _ => return String.from("refused")).span());
}

fn address(text: str) effects [alloc, trap] -> String {
    let a: IpAddr = text.parse() catch _ => return String.from("refused");
    return String.format(f"{a} {a.is_loopback()}");
}

fn date(text: str) effects [alloc, trap] -> String {
    let t: DateTime = text.parse() catch _ => return String.from("refused");
    let again: DateTime = String.format(f"{t}").as_str().parse() catch _ => trap("its own text");
    assert(again == t and DateTime.from_unix_seconds(t.unix_seconds(), t.nanos()) == t);
    let (year, week) = t.date().iso_week();
    let next: DateTime = t.plus(Duration.from_millis(12_345_678_901));
    assert(next.since(t) == Duration.from_millis(12_345_678_901));
    return String.format(f"{t} {t.unix_seconds()} {t.date().weekday()} {t.date().day_of_year()} {year} {week} {next}");
}

fn main() effects [alloc, io, trap] {
    let all: String = io.read_text() catch _ => trap("no input");
    for job in all.split("\0") {
        let (kind, text) = job.split_once(":") orelse break;
        let result: String = match kind {
            "t" => table(text),
            "b" => bytes(text),
            "d" => decoded(text),
            "D" => date(text),
            _ => address(text),
        };
        io.print(f"{result}\0");
    }
}
"""


def table(text):
    rows = list(csv.reader(io.StringIO(text, newline=""), strict=True))
    out = io.StringIO()
    w = csv.writer(out, lineterminator="\n")
    # Python reads an empty line as a row without values, and writes such a row as an empty line.
    w.writerows([r or [""] for r in rows])
    return out.getvalue()


def plain(text):
    b = text.encode()
    return f"{b.hex()} {base64.b64encode(b).decode()} {base64.urlsafe_b64encode(b).decode().rstrip('=')}"


def decoded(text):
    t = text.rstrip("=") if len(text) % 4 == 0 and not text.endswith("===") else text
    b = base64.b64decode(t.replace("-", "+").replace("_", "/") + "=" * (-len(t) % 4), validate=True)
    if base64.b64encode(b).decode().rstrip("=") != t.replace("-", "+").replace("_", "/"):
        raise ValueError
    return b.hex()


def address(text):
    if "%" in text or not text.isascii():
        raise ValueError
    a = ipaddress.ip_address(text)
    # Python writes an IPv4 address in an IPv6 one with digits in base 16; RFC 5952 wants it as it is known.
    shown = f"::ffff:{a.ipv4_mapped}" if a.version == 6 and a.ipv4_mapped else str(a)
    return f"{shown} {str(a.is_loopback).lower()}"


DATE = re.compile(r"\d{4}-\d\d-\d\d[Tt ]\d\d:\d\d:\d\d(\.\d+)?([Zz]|[+-]\d\d:\d\d)", re.ASCII)


def date(text):
    if not DATE.fullmatch(text):
        raise ValueError
    whole, part, zone = re.fullmatch(r"([^.]*?)(?:\.(\d+))?([Zz]|[+-]\d\d:\d\d)", text).groups()
    try:
        t = datetime.datetime.fromisoformat(whole.upper().replace("T", " ") + zone.upper().replace("Z", "+00:00")).astimezone(datetime.UTC)
    except OverflowError:
        return None
    nanos = int(((part or "") + "000000000")[:9])

    def shown(t, nanos):
        return t.strftime("%Y-%m-%dT%H:%M:%S").rjust(19, "0") + (f".{nanos:09}".rstrip("0") if nanos else "") + "Z"

    seconds = (t - datetime.datetime(1970, 1, 1, tzinfo=datetime.UTC)) // datetime.timedelta(seconds=1)
    try:
        total = nanos + 901_000_000
        next_ = t + datetime.timedelta(seconds=12_345_678 + total // 10**9)
    except OverflowError:
        return None
    day = t.date()
    weekday = "Weekday." + day.strftime("%A").lower()
    return f"{shown(t, nanos)} {seconds} {weekday} {day.timetuple().tm_yday} {day.isocalendar().year} {day.isocalendar().week} {shown(next_, total % 10**9)}"


def job(r):
    kind = r.choice("tbdaD")
    if kind == "t":
        rows = [[r.choice(["", "a", "b c", "x,y", 'q"', "l\nm", "ż", "r\r\ns", " "]) for _ in range(r.randrange(1, 5))] for _ in range(r.randrange(5))]
        out = io.StringIO()
        csv.writer(out, lineterminator=r.choice(["\n", "\r\n"]), quoting=r.choice([csv.QUOTE_ALL, csv.QUOTE_MINIMAL])).writerows(rows)
        text = out.getvalue()
    elif kind == "b":
        text = "".join(r.choice("aż€😀\n\x7f") for _ in range(r.randrange(12)))
    elif kind == "d":
        text = base64.b64encode(r.randbytes(r.randrange(8))).decode()
        text = r.choice([text, text.rstrip("="), text.replace("+", "-").replace("/", "_")])
    elif kind == "D":
        text = f"{r.choice([r.randrange(1, 9999), r.randrange(1960, 2040)]):04}-{r.randrange(1, 13):02}-{r.randrange(1, 32):02}{r.choice('Tt ')}{r.randrange(24):02}:{r.randrange(60):02}:{r.randrange(60):02}"
        text += r.choice(["", ".5", ".123456789123", f".{r.randrange(1000)}"]) + r.choice(["Z", "z", "+01:00", f"-{r.randrange(24):02}:{r.randrange(60):02}"])
    elif r.randrange(3):
        a = r.getrandbits(128)
        for _ in range(r.randrange(4)):
            a &= ~(0xFFFF << 16 * r.randrange(8)) & ~(0xFFFF << 16 * r.randrange(8))
        if r.randrange(8) == 0:
            a = 0xFFFF << 32 | a >> 96
        a = ipaddress.IPv6Address(r.choice([a, a, 1, 0]))
        text = r.choice([str(a), a.exploded, str(a).upper(), str(a)[: str(a).rfind(":") + 1] + "1.2.3.4"])
    else:
        text = str(ipaddress.IPv4Address(r.choice([r.getrandbits(32), 0x7F000000 | r.getrandbits(24)])))
    if r.randrange(3) == 0 and text:
        for _ in range(r.randrange(1, 3)):
            i = r.randrange(len(text) + 1)
            text = text[:i] + r.choice(["", ":", ".", "0", '"', ",", "=", "A", "::", "f", "\n"]) + text[i + r.randrange(2) :]
    return kind, text


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--opc", required=True)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--count", type=int, default=20000)
    a = p.parse_args()
    a.opc = str(Path(a.opc).resolve())
    r = random.Random(a.seed)
    jobs = [job(r) for _ in range(a.count)]
    # A single `\r` ends a line for `parse.csv` and is refused or kept by Python, depending on what follows.
    jobs = [j for j in jobs if j[0] != "t" or "\r" not in j[1].replace("\r\n", "")]
    with tempfile.TemporaryDirectory() as d:
        (Path(d) / "texts.op").write_text(Opoka)
        subprocess.run([a.opc, "fix", "texts.op"], cwd=d, check=True, stdout=subprocess.DEVNULL)
        subprocess.run([a.opc, "build", "--release", "-o", "texts", "texts.op"], cwd=d, check=True)
        given = "".join(f"{k}:{t}\0" for k, t in jobs).encode()
        got = subprocess.run(["./texts"], cwd=d, input=given, capture_output=True, check=True).stdout.decode().split("\0")[:-1]
    assert len(got) == len(jobs)
    wrong = refused = 0
    for (kind, text), g in zip(jobs, got):
        try:
            want = {"t": table, "b": plain, "d": decoded, "a": address, "D": date}[kind](text)
        except (ValueError, csv.Error):
            want = "refused"
        refused += want == "refused"
        # A year that Python does not have.
        if want is not None and want != g:
            wrong += 1
            if wrong < 12:
                print(f"{kind} {text!r}: {g!r} instead of {want!r}")
    print(f"{len(jobs)} texts, {refused} of them refused, {wrong} wrong")
    sys.exit(wrong > 0)


main()
