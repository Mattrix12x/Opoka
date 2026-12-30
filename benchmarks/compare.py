#!/usr/bin/env python3
"""Compares Opoka with C, C++, Rust and Zig.

    compare.py speed   [--times N] [--only NAME,NAME]
    compare.py count   [--only NAME,NAME]
    compare.py start   [--times N]
    compare.py compile [--times N] [--functions N] [--only NAME;NAME]
    compare.py show    [FILE]

`speed` builds the programs in `kernels` and `library` in every language, checks that all say the same, and measures time,
memory and size. `count` counts the instructions that they execute, optimised and not, which is nearly the same every time but
takes long (it needs Valgrind). `start` is `speed` with the smallest program. `compile` measures the compilers with programs of all sizes, on one
processor and on all, from nothing and after a small change. With `--only`, the other compilers keep
the numbers that `results/compile.json` has. Each writes what it finds into `results/NAME.json`, and `show`
makes tables of that.

It needs gcc, g++, clang, clang++, rustc and Zig 0.17 (as `zig`, or from `pip install ziglang`). A compiler that is not
there is left out. `docs/PERFORMANCE.md` says what the numbers mean.
"""
import argparse
import datetime
import json
import os
import platform
import re
import shutil
import statistics
import subprocess
import sys
import tempfile

import generate

HERE = os.path.dirname(os.path.abspath(__file__))
SUFFIX = generate.SUFFIX


def zig():
    if shutil.which("zig"):
        return ["zig"]
    r = subprocess.run([sys.executable, "-m", "ziglang", "version"], capture_output=True)
    return [sys.executable, "-m", "ziglang"] if r.returncode == 0 else None


def ways(opc):
    """How each program is built: the language, what has to be there, and the command without its files."""
    z = zig()
    # The same processor for all: Zig would take the one that it runs on, and the others the oldest with 64 bits. All use the
    # same C library, whose memory allocator matters for some programs.
    zig_build = lambda mode: [*(z or []), "build-exe", "-O", mode, "-target", "x86_64-linux-gnu", "-mcpu", "x86_64", "-lc"]
    rust = ["rustc", "--edition", "2024", "-C", "opt-level=3"]
    return {
        "Opoka": ("opoka", opc, [opc, "build", "--release", "--backend", "llvm"]),
        "Opoka, Cranelift": ("opoka", opc, [opc, "build", "--release", "--backend", "cranelift"]),
        "Opoka, not optimised": ("opoka", opc, [opc, "build"]),
        "C, gcc -O2": ("c", "gcc", ["gcc", "-O2"]),
        "C, gcc -O3": ("c", "gcc", ["gcc", "-O3"]),
        "C, clang -O3": ("c", "clang", ["clang", "-O3"]),
        "C++, g++ -O3": ("c++", "g++", ["g++", "-std=c++20", "-O3"]),
        "C++, clang++ -O3": ("c++", "clang++", ["clang++", "-std=c++20", "-O3"]),
        "Rust": ("rust", "rustc", rust),
        "Rust, with checks": ("rust", "rustc", [*rust, "-C", "overflow-checks=on"]),
        "Zig, ReleaseFast": ("zig", z and z[0], zig_build("ReleaseFast")),
        "Zig, ReleaseSafe": ("zig", z and z[0], zig_build("ReleaseSafe")),
    }


def ways_to_count(opc):
    """Fewer ways, and some without an optimiser, to see what that is worth."""
    chosen = ["Opoka", "Opoka, not optimised", "C, gcc -O2", "C, clang -O3", "Rust", "Rust, with checks", "Zig, ReleaseFast", "Zig, ReleaseSafe"]
    more = {"C, gcc -O0": ("c", "gcc", ["gcc", "-O0"]), "Rust, not optimised": ("rust", "rustc", ["rustc", "--edition", "2024"])}
    return {**{h: w for h, w in ways(opc).items() if h in chosen}, **more}


def there(tool):
    return bool(tool) and shutil.which(tool) is not None


def command(way, source, out):
    language, _, words = way
    if language == "zig":
        return [*words, source, "-femit-bin=" + out]
    return [*words, "-o", out, source, *(["-Wl,--as-needed", "-lm", "-pthread"] if language in ("c", "c++") else [])]


class Launcher:
    def __init__(self, directory):
        self.path = os.path.join(directory, "launch")
        self.out = os.path.join(directory, "output")
        subprocess.run(["cc", "-O1", "-static", "-o", self.path, os.path.join(HERE, "launch.c")], check=True)

    def run(self, words, times=1, cwd=None, env=None):
        """Runs a command some times: a list of (milliseconds, milliseconds of all processors, KiB, status)."""
        r = subprocess.run([self.path, str(times), self.out, *words], capture_output=True, text=True, cwd=cwd, env=env)
        rows = [[int(x) for x in line.split()] for line in r.stdout.splitlines()]
        if any(row[3] for row in rows) or len(rows) != times:
            sys.exit(f"{' '.join(words)} failed:\n{r.stderr[-3000:]}")
        return [(a / 1e6, b / 1e3, c, d) for a, b, c, d in rows]

    def output(self):
        with open(self.out, "rb") as f:
            return f.read()


def spread(values):
    """What is kept of several times: the median, and the shortest and the longest."""
    return [round(statistics.median(values), 3), round(min(values), 3), round(max(values), 3)]


def instructions(program, directory):
    r = subprocess.run(["valgrind", "--tool=cachegrind", "--cache-sim=no", "--cachegrind-out-file=/dev/null", program], capture_output=True, text=True, cwd=directory)
    return int(re.search(r"I +refs: +([\d,]+)", r.stderr)[1].replace(",", ""))


def sizes(program, directory):
    bare = os.path.join(directory, "stripped")
    subprocess.run(["strip", "-o", bare, program], check=True)
    return os.path.getsize(program), os.path.getsize(bare)


def sources(name):
    for group in ("kernels", "library", "start"):
        if os.path.exists(os.path.join(HERE, group, name + ".op")):
            return {language: p for language, s in SUFFIX.items() if os.path.exists(p := os.path.join(HERE, group, f"{name}.{s}"))}
    sys.exit(f"there is no program `{name}`")


def build(d, name, how, way, files):
    language = way[0]
    # Numbers tell them apart: the names of two ways can be the same without their signs.
    out = os.path.join(d, f"{name}-{len(os.listdir(d))}")
    env = dict(os.environ, OPC_CACHE="off", ZIG_LOCAL_CACHE_DIR=os.path.join(d, "zig"))
    r = subprocess.run(command(way, files[language], out), capture_output=True, text=True, env=env, cwd=d)
    if r.returncode != 0:
        sys.exit(f"{name}, {how}: {r.stdout}{r.stderr}")
    return out


def count(names, opc):
    result = {}
    with tempfile.TemporaryDirectory() as d:
        for name in names:
            files = sources(name)
            chosen = {how: way for how, way in ways_to_count(opc).items() if way[0] in files and there(way[1])}
            result[name] = {how: {"instructions": instructions(build(d, name, how, way, files), d)} for how, way in chosen.items()}
            print(name, end=" ", file=sys.stderr, flush=True)
    print(file=sys.stderr)
    return result


def measure(names, times, opc):
    result = {}
    with tempfile.TemporaryDirectory() as d:
        launch = Launcher(d)
        for name in names:
            files = sources(name)
            programs = {how: build(d, name, how, way, files) for how, way in ways(opc).items() if way[0] in files and there(way[1])}
            runs, outputs = {how: [] for how in programs}, {}
            # In turn, so that a slow minute of the machine hits all of them.
            for _ in range(times):
                for how, program in programs.items():
                    runs[how] += launch.run([program])
                    outputs[how] = launch.output()
            first = next(iter(outputs))
            for how, o in outputs.items():
                if o != outputs[first]:
                    sys.exit(f"{name}: {how} says {o[:200]}, and {first} says {outputs[first][:200]}")
            result[name] = {}
            for how, program in programs.items():
                size, bare = sizes(program, d)
                result[name][how] = {"ms": spread([r[0] for r in runs[how]]), "cpu": spread([r[1] for r in runs[how]]), "kib": max(r[2] for r in runs[how]), "size": size, "stripped": bare}
            print(name, end=" ", file=sys.stderr, flush=True)
    print(file=sys.stderr)
    return result


def compilers(opc):
    """How each compiler builds the generated program: the language, what has to be there, and what makes the command from
    its directory, the directory for what it keeps, and the files that it is given."""
    z = zig() or []
    rust = lambda *o: lambda d, keep, n: ["rustc", "--edition", "2024", *o, "-C", "incremental=" + keep, "-o", "main", "main.rs"]
    zigs = lambda mode: lambda d, keep, n: [*z, "build-exe", "-O", mode, "-target", "x86_64-linux-gnu", "-mcpu", "x86_64", "-lc", "--cache-dir", keep, "main.zig"]
    make = lambda cc, flags: lambda d, keep, n: ["make", "-s", f"-j{n}", "CC=" + cc, "FLAGS=" + flags]
    opoka = lambda *o: lambda d, keep, n: [opc, "build", *o, "-o", "main", *sorted(f for f in os.listdir(d) if f.endswith(".op"))]
    return {
        "quick": {
            "Opoka": ("opoka", opc, opoka()),
            "C, gcc -O0": ("c", "gcc", make("gcc", "-O0")),
            "C, clang -O0": ("c", "clang", make("clang", "-O0")),
            "C++, g++ -O0": ("c++", "g++", make("g++", "-O0")),
            "Rust": ("rust", "rustc", rust()),
            "Zig": ("zig", z and z[0], zigs("Debug")),
        },
        "optimised": {
            "Opoka": ("opoka", opc, opoka("--release", "--backend", "llvm")),
            "Opoka, Cranelift": ("opoka", opc, opoka("--release", "--backend", "cranelift")),
            "C, gcc -O2": ("c", "gcc", make("gcc", "-O2")),
            "C, clang -O3": ("c", "clang", make("clang", "-O3")),
            "C++, g++ -O2": ("c++", "g++", make("g++", "-O2")),
            "Rust": ("rust", "rustc", rust("-C", "opt-level=3")),
            "Zig": ("zig", z and z[0], zigs("ReleaseFast")),
        },
        "check": {
            "Opoka": ("opoka", opc, lambda d, keep, n: [opc, "check", *sorted(f for f in os.listdir(d) if f.endswith(".op"))]),
            "C, gcc": ("c", "gcc", lambda d, keep, n: ["gcc", "-fsyntax-only", "-Wall", *sorted(f for f in os.listdir(d) if f.endswith(".c"))]),
            "C++, g++": ("c++", "g++", lambda d, keep, n: ["g++", "-std=c++20", "-fsyntax-only", "-Wall", *sorted(f for f in os.listdir(d) if f.endswith(".cpp"))]),
            "Rust": ("rust", "rustc", lambda d, keep, n: ["rustc", "--edition", "2024", "--emit=metadata", "-C", "incremental=" + keep, "main.rs"]),
            "Zig": ("zig", z and z[0], lambda d, keep, n: [*z, "build-exe", "-fno-emit-bin", "-target", "x86_64-linux-gnu", "-lc", "--cache-dir", keep, "main.zig"]),
        },
    }


def compile_times(functions, times, opc, only=None):
    """The time from nothing, on one processor, again after a change of one number in one function, and when nothing changed."""
    modules = max(1, functions // generate.EACH)
    result, processors = {}, os.cpu_count()
    with tempfile.TemporaryDirectory() as top:
        launch = Launcher(top)
        for goal, tools in compilers(opc).items():
            result[goal] = {}
            for how, (language, tool, make) in tools.items():
                if not there(tool) or only and how not in only:
                    continue
                row = {k: [] for k in ("all", "one", "changed", "again")}
                most, said = 0, None
                for _ in range(times):
                    for kind in ("one", "all"):
                        d, keep = os.path.join(top, "program"), os.path.join(top, "keep")
                        shutil.rmtree(d, ignore_errors=True)
                        shutil.rmtree(keep, ignore_errors=True)
                        os.makedirs(keep)
                        generate.write(d, language, modules)
                        env = dict(os.environ, OPC_CACHE=keep)
                        n = 1 if kind == "one" else processors
                        run = lambda: launch.run([*(["taskset", "-c", "0"] if n == 1 else []), *make(d, keep, n)], cwd=d, env=env)[0]
                        r = run()
                        row[kind].append(r[0])
                        most = max(most, r[2])
                        if kind == "all":
                            row["again"].append(run()[0])
                            # A make that looks at times needs a file that is newer.
                            generate.write(d, language, modules, changed=modules // 2 * generate.EACH + 57)
                            row["changed"].append(run()[0])
                        if goal != "check":
                            o = subprocess.run([os.path.join(d, "main")], capture_output=True).stdout
                            if kind == "one":
                                said = said or o
                                if o != said or said != result.setdefault("says", said.decode()).encode():
                                    sys.exit(f"{how}: the program says {o}, and it has to be {result['says']}")
                            elif not o or o == said:
                                sys.exit(f"{how}: the change has not come into the program")
                result[goal][how] = {**{k: spread(v) for k, v in row.items()}, "kib": most}
                print(f"{goal}/{how}", end="; ", file=sys.stderr, flush=True)
    print(file=sys.stderr)
    result.pop("says", None)
    lines = {}
    with tempfile.TemporaryDirectory() as d:
        for language in SUFFIX:
            generate.write(os.path.join(d, language), language, modules)
            lines[language] = sum(sum(1 for _ in open(os.path.join(d, language, f))) for f in os.listdir(os.path.join(d, language)))
    return {"functions": modules * generate.EACH, "modules": modules, "lines": lines, "times": result}


def machine(opc):
    first = lambda words: (subprocess.run(words, capture_output=True, text=True).stdout.splitlines() or ["?"])[0]
    cpu = re.search(r"model name\s*: (.*)", open("/proc/cpuinfo").read())
    tools = {"opc": [opc, "--version"], "gcc": ["gcc", "--version"], "clang": ["clang", "--version"], "rustc": ["rustc", "--version"], "zig": [*(zig() or ["false"]), "version"]}
    return {"date": datetime.date.today().isoformat(), "cpu": cpu[1] if cpu else "?", "processors": os.cpu_count(), "system": platform.release(), "tools": {k: first(w) for k, w in tools.items() if there(w[0])}}


# ---- tables ----


def table(rows, head):
    out = ["| " + " | ".join(head) + " |", "|---|" + "---:|" * (len(head) - 1)]
    out += ["| " + " | ".join(r) + " |" for r in rows]
    return "\n".join(out)


def show_programs(data, what, form, total):
    """A line for each program and a column for each way, and the geometric means against the first way."""
    hows = list(dict.fromkeys(h for r in data.values() for h in r))
    get = lambda r, h: what(r[h]) if h in r and what(r[h]) is not None else None
    rows = [[n, *("" if get(r, h) is None else form(get(r, h)) for h in hows)] for n, r in data.items()]
    if total:
        means = []
        for h in hows:
            ratios = [get(r, h) / get(r, hows[0]) for r in data.values() if get(r, h) and get(r, hows[0])]
            means.append(f"{statistics.geometric_mean(ratios):.2f}" if ratios else "")
        rows.append(["against Opoka", *means])
    return table(rows, ["", *hows])


def show(path):
    r = json.load(open(path))
    kind, data = r["kind"], r["data"]
    print(f"{r['machine']['date']}, {r['machine']['cpu']}, {r['machine']['processors']} processors; " + ", ".join(r["machine"]["tools"].values()) + "\n")
    if kind == "compile":
        for goal, tools in data["times"].items():
            print(f"### {goal}: {data['functions']} functions in {data['modules']} files\n")
            seconds = lambda x: f"{x[0] / 1000:.2f}"
            print(table([[h, seconds(t["all"]), seconds(t["one"]), seconds(t["changed"]), seconds(t["again"]), f"{t['kib'] / 1024:.0f}"] for h, t in tools.items()], ["", "s", "on one processor", "after a change", "nothing changed", "MB"]) + "\n")
        return
    if kind == "count":
        print("### Millions of instructions\n\n" + show_programs(data, lambda x: x["instructions"] / 1e6, lambda v: f"{v:.1f}" if v < 10 else f"{v:.0f}", True) + "\n")
        return
    print("### Milliseconds\n\n" + show_programs(data, lambda x: x["ms"][0], lambda v: f"{v:.2f}" if v < 10 else f"{v:.0f}", True) + "\n")
    print("### Most memory, MB\n\n" + show_programs(data, lambda x: x["kib"] / 1024, lambda v: f"{v:.1f}", True) + "\n")
    print("### Size of the program without names, KB\n\n" + show_programs(data, lambda x: x["stripped"] / 1000, lambda v: f"{v:.0f}", True) + "\n")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("what", choices=["speed", "count", "start", "compile", "show"])
    p.add_argument("file", nargs="?")
    p.add_argument("--opc", default=os.path.join(HERE, "../compiler/target/release/opc"))
    p.add_argument("--times", type=int)
    p.add_argument("--only")
    p.add_argument("--functions", type=int, default=5000)
    p.add_argument("-o", "--out")
    args = p.parse_args()
    if args.what == "show":
        for f in [args.file] if args.file else sorted(os.path.join(HERE, "results", f) for f in os.listdir(os.path.join(HERE, "results")) if f.endswith(".json")):
            show(f)
        return
    opc = os.path.abspath(args.opc)
    names = lambda group: sorted(f[:-3] for f in os.listdir(os.path.join(HERE, group)) if f.endswith(".op"))
    if args.what == "compile":
        data = compile_times(args.functions, args.times or 3, opc, args.only and args.only.split(";"))
        if args.only:
            with open(os.path.join(HERE, "results", "compile.json")) as f:
                before = json.load(f)["data"]
            if before["functions"] != data["functions"]:
                sys.exit(f"the other compilers were measured with {before['functions']} functions")
            data["times"] = {goal: {**rows, **data["times"][goal]} for goal, rows in before["times"].items()}
    else:
        chosen = names("start") if args.what == "start" else names("kernels") + names("library")
        if args.only:
            chosen = [n for n in chosen if n in args.only.split(",")]
        data = count(chosen, opc) if args.what == "count" else measure(chosen, args.times or (101 if args.what == "start" else 7), opc)
    out = args.out or os.path.join(HERE, "results", args.what + ".json")
    os.makedirs(os.path.dirname(out), exist_ok=True)
    with open(out, "w") as f:
        json.dump({"kind": args.what, "machine": machine(opc), "data": data}, f, indent=1)
        f.write("\n")
    show(out)


if __name__ == "__main__":
    main()
