#!/usr/bin/env python3
"""Follows the compiler's suggestions, as an agent does, and looks for those that lead nowhere.

    repairs.py [--opc PATH] [--steps N] [--show N] [FILE...]

Each program is repaired one fix at a time: always the first one that the compiler offers, certain or not. That must not lead back to
a program that was there before, a fix must not leave a program that can no longer be parsed if it could be before, and
the problem that a certain fix is for must be gone after it.

The programs are the wrong ones of the compiler's tests and of the specification, or the FILEs. Exit code 1: something
leads nowhere.
"""
import argparse
import concurrent.futures
import json
import os
import re
import subprocess
import sys
import tempfile

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "../.."))
TESTS = os.path.join(ROOT, "compiler/crates/opoka-query/tests")


def programs():
    """The wrong programs that are written down somewhere, each with a name."""
    for name in ["codes.txt", "ownership.txt", "features.txt", "library.txt"]:
        path = os.path.join(TESTS, name)
        if not os.path.exists(path):
            continue
        marks = {"<CR>": "\r", "<BOM>": "\ufeff", "<ZWSP>": "\u200b", "<BIDI>": "\u202e"}
        for i, part in enumerate(re.split(r"^(?:====?|####) ", open(path).read(), flags=re.M)[1:]):
            head, body = part.split("\n", 1)
            for mark, text in marks.items():
                body = body.replace(mark, text)
            yield f"{name} {i}: {head}", body
    for top, _, names in os.walk(os.path.join(ROOT, "specification")):
        for name in sorted(names):
            path = os.path.join(top, name)
            if name.endswith(".op"):
                yield os.path.relpath(path, ROOT), open(path).read()
            elif name.endswith(".md"):
                for i, m in enumerate(re.finditer(r"```opoka\n(// rejects.*?)```", open(path).read(), re.S)):
                    yield f"{name} {i}", m[1]


def problems(opc, text):
    with tempfile.TemporaryDirectory() as d:
        path = os.path.join(d, "p.op")
        with open(path, "wb") as f:
            f.write(text)
        done = subprocess.run([opc, "check", "--json", path], capture_output=True, timeout=60, env=dict(os.environ, OPC_CACHE="off"))
        if done.returncode not in (0, 1) or not done.stdout.strip():
            return None
        return [p for p in json.loads(done.stdout)["diagnostics"] if p["severity"] == "error"]


def follow(opc, name, text, steps):
    """What is wrong with the way that the fixes lead, or how it ended."""
    now = text.encode()
    seen = {now: 0}
    path = []
    here = problems(opc, now)
    if here is None:
        return "bad", f"{name}: the compiler gave no answer"
    for step in range(1, steps + 1):
        if not here:
            return "right", len(path)
        choice = next(((p, f) for p in here for f in p.get("fixes", [])), None)
        if choice is None:
            return "open", len(path)
        problem, fix = choice
        after = now
        for r in sorted(fix["replace"], key=lambda r: -r["start"]):
            after = after[: r["start"]] + r["text"].encode() + after[r["end"] :]
        path.append(f"  {problem['code']} at line {problem['span']['line']}: {problem['message']}\n     -> {fix['title']} ({fix['grade']})")
        story = "\n".join(path)
        if after in seen:
            return "bad", f"{name}: round in a circle, back to step {seen[after]}\n{story}"
        seen[after] = step
        then = problems(opc, after)
        if then is None:
            return "bad", f"{name}: the compiler gave no answer\n{story}"
        # What could not be parsed is a node of its own.
        parses = lambda ps: not any(".error." in p.get("decl", "") for p in ps)
        if parses(here) and not parses(then):
            return "bad", f"{name}: the fix breaks the program\n{story}\n{after.decode(errors='replace')}"
        count = lambda ps: sum((p["code"], p["message"]) == (problem["code"], problem["message"]) for p in ps)
        if fix["grade"] == "auto" and count(then) >= count(here):
            return "bad", f"{name}: a certain fix that changes nothing\n{story}\n{after.decode(errors='replace')}"
        now, here = after, then
    return "bad", f"{name}: no end after {steps} fixes\n" + "\n".join(path)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--opc", default=os.path.join(ROOT, "compiler/target/release/opc"))
    p.add_argument("--steps", type=int, default=40)
    p.add_argument("--show", type=int, default=1000)
    p.add_argument("files", nargs="*")
    o = p.parse_args()
    all_of_them = [(f, open(f, errors="replace").read()) for f in o.files] or list(programs())
    ends = {"right": 0, "open": 0, "bad": 0}
    with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as pool:
        for end, what in pool.map(lambda x: follow(o.opc, *x, o.steps), all_of_them):
            ends[end] += 1
            if end == "bad" and ends["bad"] <= o.show:
                print(what, end="\n\n", flush=True)
    print(f"{len(all_of_them)} programs: {ends['right']} end without a problem, {ends['open']} with one that has no fix, {ends['bad']} lead nowhere")
    sys.exit(ends["bad"] > 0)


if __name__ == "__main__":
    main()
