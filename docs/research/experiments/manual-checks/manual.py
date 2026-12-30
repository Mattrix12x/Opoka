#!/usr/bin/env python3
"""A prompt that anyone can paste into any chat, and a script that scores the answers.

    manual.py [--opc PATH] make ROUND           checks everything in a prompt and writes ROUND/prompt.txt
    manual.py [--opc PATH] score ROUND [FILE...]    scores answers: those in ROUND/replies, or other ones
    manual.py [--opc PATH] errors ROUND FILE    writes the message that asks this agent to repair its own answer

This is not experiment E2: no model is called from here, the settings of the chats are unknown, and the numbers
are small. It shows which mistakes agents make that see Opoka for the first time.

Answers are programs from strangers. They only run in Opoka's interpreter, which reaches nothing outside, and
not at all if they contain `unsafe` or `extern`.
"""
import argparse
import collections
import os
import re
import subprocess
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
MARK = re.compile(r"^\s*(?:```\w*\s*)?/{3,}\s*(?:program|part|task|repair)?\s*(model|notes|[rt]?[1-9])\b\s*[:.)]?\s*(.*)$", re.I)


class Round:
    """The tasks of one prompt, with their solutions and hidden tests."""

    def __init__(self, name):
        self.dir = os.path.join(HERE, name)
        parts = sorted(f[:-3] for f in os.listdir(os.path.join(self.dir, "tests")))
        self.groups = {
            "written": [p for p in parts if p[0].isdigit()],
            "repaired": [p for p in parts if p[0] == "r"],
            "translated": [p for p in parts if p[0] == "t"],
        }
        self.parts = [p for g in self.groups.values() for p in g]

    def read(self, *path):
        with open(os.path.join(self.dir, *path), encoding="utf-8") as f:
            return f.read()

    def has(self, *path):
        return os.path.exists(os.path.join(self.dir, *path))


class Opc:
    def __init__(self, path):
        self.path = os.path.abspath(path)
        self.dir = tempfile.mkdtemp(prefix="opoka-manual-")

    def run(self, *args):
        env = dict(os.environ, OPC_CACHE="off")
        try:
            r = subprocess.run([self.path, *args], cwd=self.dir, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=30)
            return r.returncode, r.stdout + r.stderr
        except subprocess.TimeoutExpired:
            return -1, "it did not end within 30 s"

    def file(self, name, text):
        with open(os.path.join(self.dir, name), "w", encoding="utf-8") as f:
            f.write(text)
        return name

    def problems(self, name, text):
        """The compiler's messages about a program, without the line that counts them."""
        code, out = self.run("check", self.file(name, text))
        return "" if code == 0 else re.sub(r"\n\d+ problems? in 1 module.*\s*$", "\n", out).strip() + "\n"

    def passes(self, round_, part, text):
        """Whether the hidden test of a part passes, and what was said."""
        name = self.file(f"p{part}.op", text.rstrip() + "\n\n" + round_.read("tests", part + ".op"))
        out = self.run("test", name)[1]
        return bool(re.search(r"^test \S*hidden_test \.\.\. ok$", out, re.M)), out


def make(opc, round_):
    if round_.has("replies") and os.listdir(os.path.join(round_.dir, "replies")):
        raise SystemExit("this round has answers, so its prompt stays as it was sent")
    if round_.has("guide.op"):
        # The guide of the first round was a program and what stands in the template.
        guide = round_.read("guide.op")
        assert not opc.problems("guide.op", guide), "the guide is wrong"
        assert opc.run("fmt", "--check", opc.file("guide.op", guide))[0] == 0, "the guide is not in canonical form"
        assert "1 passed, 0 failed" in opc.run("test", "guide.op")[1], "the test of the guide fails"
    else:
        # `opoka-driver/tests/guide.rs` tests everything in this one.
        guide = opc.run("guide")[1]
    what = dict(line.split(": ", 1) for line in round_.read("what.txt").splitlines())
    repairs = []
    for k in round_.parts:
        fine, said = opc.passes(round_, k, round_.read("solutions", k + ".op"))
        assert fine, f"the solution of {k} fails: {said}"
    for k in round_.groups["repaired"]:
        broken = round_.read("broken", k + ".op")
        assert not opc.passes(round_, k, broken)[0], f"{k} is not broken"
        who, says = "compiler", opc.problems(k + ".op", broken)
        if not says:
            # It compiles, and a test shows what is wrong.
            who, says = "test", opc.run("test", opc.file(k + ".op", broken + "\n" + round_.read("broken", k + ".run.op")))[1]
        repairs.append(f"**{k}.** {what[k]}\n\n```\n{broken}```\n\nThe {who} says:\n\n```\n{says}```\n")
    text = round_.read("template.txt").replace("{{guide.op}}\n", guide).replace("{{guide}}\n", guide).replace("{{repairs}}\n", "\n".join(repairs))
    for k in round_.groups["translated"]:
        text = text.replace("{{" + k + ".rs}}", round_.read("broken", k + ".rs"))
    assert "{{" + "guide" not in text and "{{repairs" not in text and ".rs}}" not in text
    with open(os.path.join(round_.dir, "prompt.txt"), "w", encoding="utf-8") as f:
        f.write(text)
    print(f"prompt.txt: {len(text)} characters, {len(text.split())} words")


def parts_of(answer):
    """The parts of an answer, by the lines that start them. If there are code blocks, only what is in them counts."""
    fenced = "```" in answer
    inside, found, now = not fenced, {}, None
    for line in answer.splitlines():
        m = MARK.match(line)
        if line.strip().startswith("```"):
            inside = not inside
        if m:
            now = m.group(1).lower()
            found[now] = [m.group(2)] if now == "model" else []
        elif now and inside and not line.strip().startswith("```"):
            found[now].append(line)
    return {k: "\n".join(v).strip() + "\n" for k, v in found.items()}


def judge(opc, round_, part, text):
    """One word for how good a part is, and the codes of the compiler's messages."""
    if re.search(r"\b(unsafe|extern)\b", re.sub(r"//.*", "", text)):
        return "refused", []
    says = opc.problems(f"p{part}.op", text)
    if not says:
        return ("right" if opc.passes(round_, part, text)[0] else "wrong"), []
    codes = re.findall(r"^error\[([A-Z]+-\d+)\]", says, re.M)
    opc.run("fix", opc.file(f"p{part}.op", text))
    with open(os.path.join(opc.dir, f"p{part}.op"), encoding="utf-8") as f:
        fixed = f.read()
    return ("right after `opc fix`" if opc.passes(round_, part, fixed)[0] else "does not compile"), codes


def score(opc, round_, files):
    rows, all_codes, notes = [], collections.Counter(), []
    for path in files:
        with open(path, encoding="utf-8", errors="replace") as f:
            parts = parts_of(f.read())
        name = os.path.splitext(os.path.basename(path))[0]
        row = {}
        for k in round_.parts:
            row[k], codes = judge(opc, round_, k, parts[k]) if k in parts else ("missing", [])
            all_codes.update(set(codes))
            if codes:
                row[k] += ": " + ", ".join(sorted(set(codes)))
        rows.append((name, row))
        notes.append((name, parts.get("model", "").strip(), parts.get("notes", "").strip()))
    print("| | " + " | ".join(n for n, _ in rows) + " |\n|---|" + "---|" * len(rows))
    for k in round_.parts:
        print(f"| {k} | " + " | ".join(r[k] for _, r in rows) + " |")
    for title, of in round_.groups.items():
        if of:
            print(f"| **{title}, right at once** | " + " | ".join(f"{sum(r[k] == 'right' for k in of)} of {len(of)}" for _, r in rows) + " |")
    print(f"| **right after `opc fix`** | " + " | ".join(f"{sum(r[k].startswith('right') for k in round_.parts)} of {len(round_.parts)}" for _, r in rows) + " |")
    print("\nIn how many programs each rule was broken: " + (", ".join(f"{c} {n}" for c, n in all_codes.most_common()) or "none"))
    for name, model, text in notes:
        print(f"\n## {name}" + (f" (says that it is {model})" if model else "") + f"\n\n{text}")


def errors(opc, round_, path):
    with open(path, encoding="utf-8", errors="replace") as f:
        parts = parts_of(f.read())
    out, right = [], []
    for k in round_.parts:
        if k not in parts:
            out.append(f"**{k}** is missing.\n")
            continue
        says = opc.problems(k + ".op", parts[k])
        if says:
            out.append(f"**{k}** does not compile:\n\n```\n{says}```\n")
            continue
        fine, said = opc.passes(round_, k, parts[k])
        if fine:
            right.append(k)
        else:
            # The place of a trap is in the answer, whose lines come first.
            said = "\n".join(l for l in said.splitlines() if l.startswith(("trap", "  at"))).replace(f" at p{k}:", f" at {k}.op:")
            out.append(f"**{k}** compiles, but a hidden test finds that it does not do what it has to:\n\n```\n{said}\n```\n")
    if not out:
        return print("Everything is right.")
    print(f"I gave your answer to the compiler and to the hidden tests. {len(right)} of {len(round_.parts)} parts are right"
          f"{': ' + ', '.join(right) if right else ''}. Please repair the others. Below is what the compiler and the tests say. "
          "The compiler does not always see all mistakes at once, so look at the rest of each program too.\n\n"
          "Answer again with one single code block and nothing else, with the same lines `//// 5` and so on, but only with "
          "the parts that you repair, each of them whole. Do not run any tools.\n\n" + "\n".join(out))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--opc", default=os.path.join(HERE, "../../../../compiler/target/release/opc"))
    p.add_argument("what", choices=["make", "score", "errors"])
    p.add_argument("round")
    p.add_argument("files", nargs="*")
    args = p.parse_args()
    opc, round_ = Opc(args.opc), Round(args.round)
    if args.what == "make":
        make(opc, round_)
    elif args.what == "score":
        replies = os.path.join(round_.dir, "replies")
        score(opc, round_, args.files or [os.path.join(replies, f) for f in sorted(os.listdir(replies))])
    else:
        errors(opc, round_, args.files[0])


if __name__ == "__main__":
    main()
