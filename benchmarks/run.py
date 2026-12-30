#!/usr/bin/env python3
"""Times the kernels in Opoka and in C.

    run.py [--opc PATH] [--times N] [--only NAME,NAME] [--each] [--markdown]

Every program is built in several ways and run N times in turn; the table shows the medians in
milliseconds. A program whose output differs from that of the C program stops everything: a fast wrong
answer is no result.

--profile also builds the Opoka programs with a profile of a run of themselves.

--each also builds the Opoka programs with one pass of the optimiser left out at a time, to show what
each of them is good for.
"""
import argparse
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
PASSES = ["inline", "simplify", "flow", "thread", "hoist", "memory", "ranges", "dead", "guard", "repeat"]


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--opc", default=os.path.join(HERE, "../compiler/target/release/opc"))
    p.add_argument("--times", type=int, default=5)
    p.add_argument("--only")
    p.add_argument("--each", action="store_true")
    p.add_argument("--profile", action="store_true")
    p.add_argument("--markdown", action="store_true")
    p.add_argument("--options", default="", help="more options for the optimised Opoka programs")
    args = p.parse_args()
    env = dict(os.environ, OPC_CACHE="off")
    more = args.options.split()
    clang = shutil.which("clang")
    ways = {"opoka": ["build"], "optimised": ["build", "--release", "--backend", "cranelift", *more]}
    if clang:
        ways["LLVM alone"] = ["build", "--backend", "llvm"]
        ways["with LLVM"] = ["build", "--release", "--backend", "llvm", *more]
        if args.each:
            ways = {"with LLVM": ways["with LLVM"], "optimised": ways["optimised"]}
    if args.profile:
        ways = {**ways, "profile": [*ways["with LLVM" if clang else "optimised"], "--profile", "PROFILE"]}
    if args.each:
        for x in PASSES:
            ways["no " + x] = [*ways["optimised"], "--without", x]
    c = {"gcc -O2": ["gcc", "-O2"]}
    if clang:
        c["clang -O3"] = ["clang", "-O3"]
    names = sorted(f[:-3] for f in os.listdir(os.path.join(HERE, "kernels")) if f.endswith(".op"))
    if args.only:
        names = [n for n in names if n in args.only.split(",")]
    columns = [*ways, *c]
    rows = {}
    with tempfile.TemporaryDirectory() as d:
        for n in names:
            source = os.path.join(HERE, "kernels", n)
            programs = {}
            if args.profile:
                counting, profile = os.path.join(d, "counting"), os.path.join(d, n + ".profile")
                subprocess.run([args.opc, "build", "--release", "--profile-to", profile, "-o", counting, source + ".op"], check=True, env=env)
                subprocess.run([counting], check=True, capture_output=True)
            for how, command in [*ways.items(), *c.items()]:
                out = os.path.join(d, f"{n}-{columns.index(how)}")
                if how in ways:
                    build = [args.opc, *[os.path.join(d, n + ".profile") if c == "PROFILE" else c for c in command], "-o", out, source + ".op"]
                else:
                    build = [*command, "-o", out, source + ".c", "-lm"]
                r = subprocess.run(build, capture_output=True, text=True, env=env)
                if r.returncode != 0:
                    sys.exit(f"{n}, {how}: {r.stdout}{r.stderr}")
                programs[how] = out
            times, outputs = {h: [] for h in programs}, {}
            for _ in range(args.times):
                for how, program in programs.items():
                    start = time.perf_counter()
                    r = subprocess.run([program], capture_output=True, text=True)
                    times[how].append((time.perf_counter() - start) * 1000)
                    outputs[how] = (r.returncode, r.stdout)
            for how, o in outputs.items():
                if o != outputs["gcc -O2"]:
                    sys.exit(f"{n}: {how} gives {o}, and gcc -O2 gives {outputs['gcc -O2']}")
            rows[n] = {h: statistics.median(t) for h, t in times.items()}
            print(".", end="", file=sys.stderr, flush=True)
    print(file=sys.stderr)
    if args.markdown:
        print("| | " + " | ".join(columns) + " |\n|---|" + "---:|" * len(columns))
        line = lambda name, cells: "| " + name + " | " + " | ".join(cells) + " |"
    else:
        print(f"{'':12}" + "".join(f"{x:>12}" for x in columns))
        line = lambda name, cells: f"{name:12}" + "".join(f"{x:>12}" for x in cells)
    for n, r in rows.items():
        print(line(n, [f"{r[h]:.0f}" for h in columns]))
    # How the times compare as a whole: the geometric mean of the ratios.
    base = "clang -O3" if clang else "gcc -O2"
    print(line("against " + ("clang" if clang else "gcc"), [f"{statistics.geometric_mean([r[h] / r[base] for r in rows.values()]):.2f}" for h in columns]))


if __name__ == "__main__":
    main()
