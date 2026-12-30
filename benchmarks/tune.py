#!/usr/bin/env python3
"""Searches for better decisions of the optimiser for one program.

    tune.py PROGRAM.op [--opc PATH] [--rounds N] [--times N] [--seed N] [--backend NAME] [--out POLICY]
                       [--ask COMMAND]

The optimiser writes down every choice for which it has no proof, only a rule of thumb: a policy. This
tool changes some of the answers, builds the program again and keeps the change if the program got faster.
It needs no knowledge of the compiler, and it cannot break the program: a policy chooses between ways that
are all right (`docs/OPTIMISER.md`). The output of every program is compared with the first one all the
same, and a difference would be a mistake in the compiler.

With --ask, a command proposes the changes instead of chance: a language model, or anything else. It gets a
JSON object on standard input,

    {"program": source text, "decisions": the policy, "best_ms": number,
     "tried": [{"changes": [lines], "ms": number}, ...]}

and answers with lines `KEY = ANSWER` on standard output. What the optimiser never asks for, or what is no
answer, is reported and ignored by `opc`.
"""
import argparse
import json
import os
import random
import re
import subprocess
import sys
import tempfile
import time


def main():
    p = argparse.ArgumentParser()
    p.add_argument("program")
    p.add_argument("--opc", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), "../compiler/target/release/opc"))
    p.add_argument("--rounds", type=int, default=30)
    p.add_argument("--times", type=int, default=5)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--backend", default="cranelift")
    p.add_argument("--out")
    p.add_argument("--ask")
    args = p.parse_args()
    rng = random.Random(args.seed)
    env = dict(os.environ, OPC_CACHE="off")
    with tempfile.TemporaryDirectory() as d:
        program, policy, log = (os.path.join(d, n) for n in ("program", "policy", "log"))

        def build(answers):
            """The time and the output of the program with these answers, and all decisions."""
            open(policy, "w").write("".join(f"{k} = {v}\n" for k, v in answers.items()))
            r = subprocess.run([args.opc, "build", "--release", "--backend", args.backend, "--policy", policy, "--decisions", log, "-o", program, args.program], capture_output=True, text=True, env=env)
            if r.returncode != 0:
                sys.exit(r.stdout + r.stderr)
            times = []
            for _ in range(args.times):
                start = time.perf_counter()
                out = subprocess.run([program], capture_output=True)
                times.append((time.perf_counter() - start) * 1000)
            return min(times), (out.returncode, out.stdout), open(log).read(), r.stderr

        best, expected, decisions, _ = build({})
        first, kept, tried = best, {}, []
        size = lambda text: int(m.group(1)) if (m := re.search(r"(\d+) of at most", text)) else 0
        print(f"usual decisions: {best:.1f} ms, {len(decisions.splitlines())} decisions")
        for k in range(args.rounds):
            lines = [l.split("  // ") for l in decisions.splitlines()]
            if args.ask:
                question = {"program": open(args.program).read(), "decisions": decisions, "best_ms": best, "tried": tried}
                said = subprocess.run(args.ask, shell=True, input=json.dumps(question), capture_output=True, text=True).stdout
                changes = dict(l.rsplit(" = ", 1) for l in said.splitlines() if " = " in l)
            else:
                # Those near the limit are the ones about which the rule of thumb knows least.
                near = [l for l in lines if 5 < size(l[1]) < 400]
                changes = {}
                for key, answer in (l[0].rsplit(" = ", 1) for l in rng.sample(near, min(len(near), rng.randint(1, 4)))):
                    changes[key] = {"yes": "no", "no": "yes"}.get(answer, answer)
            if not changes:
                break
            ms, output, new, problems = build({**kept, **changes})
            if output != expected:
                sys.exit(f"a policy has changed what the program does: {changes}")
            tried.append({"changes": [f"{k} = {v}" for k, v in changes.items()], "ms": ms})
            if problems:
                print(problems.strip())
            if ms < best * 0.985:
                best, decisions = ms, new
                kept.update(changes)
                print(f"round {k}: {ms:.1f} ms with " + "; ".join(tried[-1]["changes"]))
        print(f"{first:.1f} ms became {best:.1f} ms with {len(kept)} other answers, after {len(tried)} tries")
        if args.out:
            open(args.out, "w").write("".join(f"{k} = {v}\n" for k, v in kept.items()))


if __name__ == "__main__":
    main()
