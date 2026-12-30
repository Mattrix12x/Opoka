#!/usr/bin/env python3
"""Compares the library with Rust's on random texts, numbers, paths and lists.

    python3 tests/tools/library.py --opc PATH [--seed N] [--count N] [--rust-only]

Two programs that do the same read the same lines and write what the functions give. Every line that differs is shown.
It needs `rustc`.
"""

import argparse
import random
import subprocess
import tempfile
from pathlib import Path

Opoka = r'''
use alloc.path;
use std.io;

fn show(name: str, o: Option[(str, str)]) effects [io, trap] {
    match o {
        Option.some(p) => io.println(f"{name} <{p.0}> <{p.1}>"),
        Option.none => io.println(f"{name} none"),
    }
}

fn one(name: str, o: Option[str]) effects [io, trap] {
    match o {
        Option.some(p) => io.println(f"{name} <{p}>"),
        Option.none => io.println(f"{name} none"),
    }
}

fn at(name: str, o: Option[usize]) effects [io, trap] {
    match o {
        Option.some(p) => io.println(f"{name} {p}"),
        Option.none => io.println(f"{name} none"),
    }
}

fn texts(s: str, p: str) effects [alloc, io, trap] {
    at("find", s.find(p));
    at("rfind", s.rfind(p));
    if not p.is_empty() {
        io.println(f"split {s.split(p).collect[Vec[str]]().join("|")}");
        io.println(f"splitn {s.splitn(2, p).collect[Vec[str]]().join("|")}");
        io.println(f"replace {s.replace(p, "<>")}");
        let c: char = p.chars().next() orelse 'x';
        at("find char", s.find(c));
        at("rfind char", s.rfind(c));
        io.println(f"split char {s.split(c).collect[Vec[str]]().join("|")}");
        show("once", s.split_once(c));
        show("ronce", s.rsplit_once(p));
    }
    one("prefix", s.strip_prefix(p));
    one("suffix", s.strip_suffix(p));
    io.println(f"trim <{s.trim()}> <{s.trim_start()}> <{s.trim_end()}>");
    io.println(f"words {s.split_whitespace().collect[Vec[str]]().join("|")}");
    let lines: Vec[str] = s.lines().collect();
    io.println(f"lines {lines.len()} {lines.join("|")}");
    io.println(f"cases {s.to_ascii_uppercase()} {s.to_ascii_lowercase()} {s.chars().rev().collect[String]()}");
    let sum: usize = s.char_indices().map(fn (x: (usize, char)) -> usize {
        return x.0 * x.1.len_utf8();
    }).sum();
    let spaces: usize = s.chars().filter(fn (c: &char) -> bool {
        return c.is_whitespace();
    }).count();
    io.println(f"indices {sum} {spaces}");
}

fn paths(p: str, q: str) effects [alloc, io, trap] {
    one("name", path.file_name(p));
    one("parent", path.parent(p));
    one("stem", path.file_stem(p));
    one("extension", path.extension(p));
    io.println(f"join {path.join(p, q)}");
}

fn numbers(s: str) effects [io, trap] {
    let a: i64 = s.parse() catch _ => 77;
    let b: u8 = s.parse() catch _ => 77;
    let c: i128 = s.parse() catch _ => 77;
    let d: f64 = s.parse() catch _ => 0.5;
    io.println(f"numbers {a} {b} {c} {d.to_bits()}");
}

fn lists(v: Vec[i64]) effects [alloc, io, trap] {
    let n: usize = v.len();
    var a: Vec[i64] = v.clone();
    a.sort();
    io.println(f"sort {a}");
    a.dedup();
    let low5: usize = a.partition_point(fn (x: &i64) -> bool { return *x < 5; });
    io.println(f"dedup {a} {a.binary_search(&3).is_ok()} {low5}");
    a = v.clone();
    a.sort_by_key(fn (x: &i64) -> i64 { return *x % 3; });
    io.println(f"by key {a}");
    a.retain(fn (x: &i64) -> bool { return *x % 2 == 0; });
    io.println(f"retain {a}");
    a = v.clone();
    a.rotate_left(n / 3);
    io.println(f"rotate {a}");
    let out: Vec[i64] = a.drain(n / 4..n / 2).collect();
    io.println(f"drain {out} {a}");
    a.reverse();
    let chunks: Vec[i64] = v.chunks(3).map(fn (c: Span[i64]) -> i64 { return c.iter().sum(); }).collect();
    let windows: Vec[i64] = v.windows(2).map(fn (c: Span[i64]) -> i64 { return c[1] - c[0]; }).collect();
    io.println(f"views {a} {chunks} {windows}");
    let x: Vec[i64] = v.iter().copied().skip(1).step_by(2).chain(v.iter().copied().take(2)).collect();
    let y: Vec[i64] = v.iter().zip(v.iter().rev()).map(fn (p: (&i64, &i64)) -> i64 { return *p.0 * *p.1; }).collect();
    io.println(f"iterators {x} {y}");
    let low: i64 = v.iter().copied().min_by_key(fn (x: &i64) -> i64 { return *x % 4; }) orelse 99;
    let high: i64 = v.iter().copied().max_by_key(fn (x: &i64) -> i64 { return *x % 4; }) orelse 99;
    let sum: i64 = v.iter().take_while(fn (x: & &i64) -> bool { return **x != 0; }).sum();
    let rest: usize = v.iter().skip_while(fn (x: & &i64) -> bool { return **x != 0; }).count();
    io.println(f"one {low} {high} {sum} {rest}");
}

fn main() effects [alloc, io, trap] {
    let all: String = io.read_text() catch _ => trap("no input");
    for line in all.split('\0') {
        let parts: Vec[str] = line.split('\u{1}').collect();
        match parts[0] {
            "t" => texts(parts[1], parts[2]),
            "p" => paths(parts[1], parts[2]),
            "n" => numbers(parts[1]),
            "l" => lists(parts[1].split_whitespace().map(fn (x: str) -> i64 { return x.parse() catch _ => 0; }).collect[Vec[i64]]()),
            _ => trap("another kind"),
        }
    }
}
'''

RUST = r'''
use std::io::Read;
use std::path::Path;
fn show(n: &str, o: Option<(&str, &str)>) { match o { Some(p) => println!("{n} <{}> <{}>", p.0, p.1), None => println!("{n} none") } }
fn one(n: &str, o: Option<&str>) { match o { Some(p) => println!("{n} <{p}>"), None => println!("{n} none") } }
fn at(n: &str, o: Option<usize>) { match o { Some(p) => println!("{n} {p}"), None => println!("{n} none") } }
fn j<'a>(i: impl Iterator<Item = &'a str>) -> String { i.collect::<Vec<_>>().join("|") }
fn texts(s: &str, p: &str) {
    at("find", s.find(p)); at("rfind", s.rfind(p));
    if !p.is_empty() {
        println!("split {}", j(s.split(p))); println!("splitn {}", j(s.splitn(2, p))); println!("replace {}", s.replace(p, "<>"));
        let c = p.chars().next().unwrap();
        at("find char", s.find(c)); at("rfind char", s.rfind(c)); println!("split char {}", j(s.split(c)));
        show("once", s.split_once(c)); show("ronce", s.rsplit_once(p));
    }
    one("prefix", s.strip_prefix(p)); one("suffix", s.strip_suffix(p));
    println!("trim <{}> <{}> <{}>", s.trim(), s.trim_start(), s.trim_end());
    println!("words {}", j(s.split_whitespace()));
    println!("lines {} {}", s.lines().count(), j(s.lines()));
    println!("cases {} {} {}", s.to_ascii_uppercase(), s.to_ascii_lowercase(), s.chars().rev().collect::<String>());
    println!("indices {} {}", s.char_indices().map(|x| x.0 * x.1.len_utf8()).sum::<usize>(), s.chars().filter(|c| c.is_whitespace()).count());
}
fn paths(p: &str, q: &str) {
    let x = Path::new(p);
    one("name", x.file_name().map(|n| n.to_str().unwrap())); one("parent", x.parent().map(|n| n.to_str().unwrap()));
    one("stem", x.file_stem().map(|n| n.to_str().unwrap())); one("extension", x.extension().map(|n| n.to_str().unwrap()));
    println!("join {}", x.join(q).to_str().unwrap());
}
fn numbers(s: &str) { println!("numbers {} {} {} {}", s.parse::<i64>().unwrap_or(77), s.parse::<u8>().unwrap_or(77), s.parse::<i128>().unwrap_or(77), s.parse::<f64>().unwrap_or(0.5).to_bits()); }
fn lists(v: Vec<i64>) {
    let n = v.len();
    let mut a = v.clone(); a.sort(); println!("sort {a:?}"); a.dedup();
    println!("dedup {a:?} {} {}", a.binary_search(&3).is_ok(), a.partition_point(|x| *x < 5));
    a = v.clone(); a.sort_by_key(|x| x % 3); println!("by key {a:?}"); a.retain(|x| x % 2 == 0); println!("retain {a:?}");
    a = v.clone(); a.rotate_left(n / 3); println!("rotate {a:?}");
    let out: Vec<i64> = a.drain(n / 4..n / 2).collect(); println!("drain {out:?} {a:?}"); a.reverse();
    let c: Vec<i64> = v.chunks(3).map(|c| c.iter().sum()).collect(); let w: Vec<i64> = v.windows(2).map(|c| c[1] - c[0]).collect();
    println!("views {a:?} {c:?} {w:?}");
    let x: Vec<i64> = v.iter().copied().skip(1).step_by(2).chain(v.iter().copied().take(2)).collect();
    let y: Vec<i64> = v.iter().zip(v.iter().rev()).map(|p| p.0 * p.1).collect(); println!("iterators {x:?} {y:?}");
    println!("one {} {} {} {}", v.iter().copied().min_by_key(|x| x % 4).unwrap_or(99), v.iter().copied().max_by_key(|x| x % 4).unwrap_or(99),
        v.iter().take_while(|x| **x != 0).sum::<i64>(), v.iter().skip_while(|x| **x != 0).count());
}
fn main() {
    let mut all = String::new(); std::io::stdin().read_to_string(&mut all).unwrap();
    for line in all.split('\0') {
        let p: Vec<&str> = line.split('\u{1}').collect();
        match p[0] { "t" => texts(p[1], p[2]), "p" => paths(p[1], p[2]), "n" => numbers(p[1]), _ => lists(p[1].split_whitespace().map(|x| x.parse().unwrap()).collect()) }
    }
}
'''


def case(r):
    """One line of input: its kind and its parts."""
    kind = r.choice("ttttpnl")
    pick = lambda letters, most: "".join(r.choice(letters) for _ in range(r.randrange(most)))
    if kind == "t":
        letters = r.choice(["ab", "ab \n\r", "aż€😀b", "ABż \t\u2003\u00a0\u0085", "a,b\r\n"])
        return ["t", pick(letters, 14), pick(letters, 4)]
    if kind == "p":
        return ["p", pick("a/.b", 9), pick("a/.", 4)]
    if kind == "n":
        return ["n", pick(r.choice(["0123456789", "0129-+", "019.e-+", "12.5e", "09"]), r.choice([4, 9, 24, 45]))]
    return ["l", " ".join(str(r.randrange(-3, 12)) for _ in range(r.choice([0, 1, 3, 9, 40])))]


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--opc", required=True)
    a.add_argument("--seed", type=int, default=1)
    a.add_argument("--count", type=int, default=20000)
    a = a.parse_args()
    r = random.Random(a.seed)
    text = "\0".join("\x01".join(case(r)) for _ in range(a.count)).encode()
    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        (d / "a.op").write_text(Opoka, encoding="utf-8")
        (d / "r.rs").write_text(RUST, encoding="utf-8")
        subprocess.run(["rustc", "-O", "-A", "warnings", "-o", d / "r", d / "r.rs"], check=True)
        subprocess.run([a.opc, "build", "--release", "-o", d / "a", d / "a.op"], check=True)
        rust = subprocess.run([d / "r"], input=text, capture_output=True, check=True).stdout
        mine = subprocess.run([d / "a"], input=text, capture_output=True)
    x, y = mine.stdout.split(b"\n"), rust.split(b"\n")
    wrong = [(i, p, q) for i, (p, q) in enumerate(zip(x, y)) if p != q]
    for i, p, q in wrong[:20]:
        print(f"{i}: Opoka {p.decode()!r}, Rust {q.decode()!r}")
    if mine.returncode or len(x) != len(y):
        print(f"Opoka ended with {mine.returncode} after {len(x)} of {len(y)} lines: {mine.stderr.decode()}")
        raise SystemExit(1)
    print(f"{a.count} inputs, {len(y)} lines, {len(wrong)} differ")
    raise SystemExit(bool(wrong))


main()
