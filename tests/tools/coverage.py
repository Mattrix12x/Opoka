#!/usr/bin/env python3
"""Runs the tests of the compiler and says which lines of it they reach.

    cargo install llvm_profparser --version 0.16.1
    python3 tests/tools/coverage.py [--place /tmp/opoka-coverage] [--again] [--missing CRATE[/FILE]] [-- WORDS FOR cargo test]

`--missing opoka-own` shows the lines of a crate that no test reaches; with `--again`, the tests are not run, and what
the last run has left is read. The tests run the compiler in their own process and as `opc`, and both count.
"""
import argparse, collections, os, re, shutil, stat, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def run(place, words):
    shutil.rmtree(place / "counts", ignore_errors=True)
    (place / "counts").mkdir(parents=True)
    # Only the crates of this repository are measured.
    wrap = place / "rustc.sh"
    wrap.write_text('#!/bin/sh\nexec "$@" -Cinstrument-coverage\n')
    wrap.chmod(wrap.stat().st_mode | stat.S_IXUSR)
    env = {**os.environ, "RUSTC_WORKSPACE_WRAPPER": str(wrap), "CARGO_TARGET_DIR": str(place / "target"), "LLVM_PROFILE_FILE": str(place / "counts/%m.profraw")}
    return subprocess.run(["cargo", "test", "--release", "--no-fail-fast", *words], cwd=ROOT / "compiler", env=env).returncode


def lines(place):
    """For each file, how often each line that has code has run."""
    # Programs of an earlier run may lie beside these. They know the lines of older sources.
    newest = {}
    for f in (place / "target/release/deps").iterdir():
        if (m := re.fullmatch(r"(.*)-[0-9a-f]{16}", f.name)) and os.access(f, os.X_OK):
            newest.setdefault(m[1], []).append(f)
    last = max(f.stat().st_mtime for fs in newest.values() for f in fs)
    made = [f for fs in newest.values() for f in fs if last - f.stat().st_mtime < 6 * 3600]
    words = ["cov", "show"]
    for f in sorted((place / "counts").glob("*.profraw")):
        words += ["--instr-profile", str(f)]
    for f in [*made, place / "target/release/opc"]:
        words += ["--object", str(f)]
    files, now = {}, None
    for l in subprocess.run(words, stdout=subprocess.PIPE, check=True, text=True, errors="replace").stdout.splitlines():
        if l.startswith("/"):
            now = files.setdefault(l, {})
        elif now is not None and (m := re.match(r"\s*(\d+)\|\s*(\d+)\|", l)):
            now[int(m[1])] = max(now.get(int(m[1]), 0), int(m[2]))
    return files


def main():
    o = argparse.ArgumentParser(usage=__doc__)
    o.add_argument("--place", type=Path, default=Path("/tmp/opoka-coverage"))
    o.add_argument("--again", action="store_true")
    o.add_argument("--missing", action="append", default=[])
    o.add_argument("words", nargs="*")
    o = o.parse_args()
    bad = 0 if o.again else run(o.place, o.words)
    crates = collections.defaultdict(lambda: [0, 0])
    for file, counts in sorted(lines(o.place).items()):
        m = re.search(r"crates/([^/]+)/src/(.*)", file)
        if not m:
            continue
        crates[m[1]][0] += sum(n > 0 for n in counts.values())
        crates[m[1]][1] += len(counts)
        if any(f"{m[1]}/{m[2]}".startswith(x) for x in o.missing):
            text = Path(file).read_text().split("\n")
            left = [k for k, n in sorted(counts.items()) if n == 0 and re.search(r"\w", text[k - 1])]
            if left:
                print(f"== {m[1]}/src/{m[2]}")
                print("\n".join(f"{k}: {text[k - 1].strip()[:150]}" for k in left))
    if not o.missing:
        for name, (n, all_) in [*sorted(crates.items()), ("all", [sum(c[k] for c in crates.values()) for k in (0, 1)])]:
            print(f"{name:26}{n:7} of {all_:6} lines {100 * n / max(all_, 1):6.1f} %")
    sys.exit(bad)


if __name__ == "__main__":
    main()
