#!/usr/bin/env python3
"""Judges the answers of round 4: the same six programs in Opoka and in Rust.

    judge.py --opc PATH [--fix] [--show] FILE...      FILE is an answer, *.op.txt or *.rs.txt, or one program such as solutions/1.op
    judge.py --opc PATH --errors FILE                  the message that asks an agent to repair its own answer

An answer has its programs one after the other, each after a line such as `//// 1 visits`. Each program gets the example of the
task, inputs that are hard on purpose, and random ones, and has to write the same as the short programs in Python below.

Answers are programs from strangers. Those in Opoka only run in the interpreter. Those in Rust run as machine code, so they are read
first: any word that reaches files, the network, other programs or raw memory means that they do not run at all.
"""
import argparse, collections, os, random, re, subprocess, sys, tempfile

I64 = 1 << 63


class Bad(Exception):
    pass


def visits(t):
    pages, users, bad = {}, {}, 0
    for l in t.split("\n"):
        if not l:
            continue
        w = l.split(" ")
        if len(w) != 4 or not all(re.fullmatch("[0-9]+", w[i]) and int(w[i]) < 1 << 32 for i in (0, 3)) or not w[1] or not w[2]:
            bad += 1
            continue
        pages.setdefault(w[2], []).append((w[1], int(w[3])))
        users.setdefault(w[1], []).append(int(w[0]))
    out = [f"{p} visits={len(v)} users={len({u for u, _ in v})} average={sum(m for _, m in v) // len(v)} slowest={max(m for _, m in v)}"
           for p, v in sorted(pages.items(), key=lambda x: (-len(x[1]), x[0].encode()))]
    for u, v in sorted(users.items(), key=lambda x: x[0].encode()):
        v.sort()
        out.append(f"{u} sessions={1 + sum(b - a > 1800 for a, b in zip(v, v[1:]))}")
    return out + [f"bad={bad}"]


def cache(t):
    first, *rest = t.split("\n")
    c, out = collections.OrderedDict(), []
    for l in rest:
        w = l.split()
        if not w:
            continue
        if w[0] == "put":
            k, v = w[1], int(w[2])
            if k in c:
                out.append(f"was {c[k]}")
            elif len(c) == int(first):
                out.append(f"new, {c.popitem(last=False)[0]} left")
            else:
                out.append("new")
            c[k] = v
            c.move_to_end(k)
        elif w[0] == "get":
            out.append(str(c.get(w[1], "none")))
            if w[1] in c:
                c.move_to_end(w[1])
        elif w[0] == "drop":
            out.append(str(c.pop(w[1], "none")))
        else:
            out.append(" ".join(f"{k}={v}" for k, v in reversed(c.items())) or "empty")
    return out


def lisp(t):
    world, out = {}, []
    words = ("def", "let", "if", "fn")

    def name(x):
        if not isinstance(x, str) or not re.fullmatch("[a-z]+", x) or x in words:
            raise Bad("syntax")

    def check(e, top=False):
        if isinstance(e, int):
            return
        if isinstance(e, str):
            return name(e)
        if not e:
            raise Bad("syntax")
        h, n = e[0], len(e)
        if h in ("+", "-", "*", "<"):
            want, parts = 3, e[1:]
        elif h == "if":
            want, parts = 4, e[1:]
        elif h == "let":
            want, parts = 4, e[2:]
        elif h == "fn":
            want, parts = 3, e[2:]
        elif h == "def" and top:
            want, parts = 3, e[2:]
        else:
            want, parts = 2, e
        if n != want:
            raise Bad("syntax")
        if h in ("let", "fn", "def"):
            name(e[1])
        for p in parts:
            check(p)

    def read(s):
        toks = re.findall(r"[()]|[^\s()]+", s)

        def one():
            if not toks:
                raise Bad("syntax")
            x = toks.pop(0)
            if x == "(":
                l = []
                while toks and toks[0] != ")":
                    l.append(one())
                if not toks:
                    raise Bad("syntax")
                toks.pop(0)
                return l
            if re.fullmatch("-?[0-9]+", x):
                return int(x)
            return x

        e = one()
        if toks:
            raise Bad("syntax")
        check(e, True)
        return e

    def num(v):
        if not isinstance(v, int):
            raise Bad("not a number")
        return v

    def run(e, env):
        if isinstance(e, int):
            return e
        if isinstance(e, str):
            while env:
                if env[0] == e:
                    return env[1]
                env = env[2]
            if e not in world:
                raise Bad(f"unknown {e}")
            return world[e]
        h = e[0]
        if h in ("+", "-", "*", "<"):
            a, b = run(e[1], env), run(e[2], env)
            num(a), num(b)
            r = {"+": a + b, "-": a - b, "*": a * b, "<": int(a < b)}[h]
            if not -I64 <= r < I64:
                raise Bad("overflow")
            return r
        if h == "if":
            return run(e[2] if num(run(e[1], env)) else e[3], env)
        if h == "let":
            return run(e[3], (e[1], run(e[2], env), env))
        if h == "fn":
            return (e[1], e[2], env)
        f = run(e[0], env)
        a = run(e[1], env)
        if isinstance(f, int):
            raise Bad("not a function")
        return run(f[1], (f[0], a, f[2]))

    for l in t.split("\n"):
        if not l.strip():
            continue
        try:
            e = read(l)
            if isinstance(e, list) and e[0] == "def":
                world[e[1]] = run(e[2], None)
                out.append(e[1])
            else:
                v = run(e, None)
                out.append(str(v) if isinstance(v, int) else "function")
        except Bad as x:
            out.append(f"error: {x}")
    return out


def editor(t, reading=0):
    """Whether a command that leaves the text as it is counts as a change can be read in three ways: always, only for `replace`, never."""
    now, past, future, out = "", [], [], []
    for l in t.split("\n"):
        c, _, rest = l.partition(" ")
        new = None
        if c == "add":
            new = now + rest
        elif c == "insert":
            p, _, x = rest.partition(" ")
            if int(p) <= len(now):
                new = now[:int(p)] + x + now[int(p):]
            else:
                out.append("error: position")
        elif c == "delete":
            p, n = map(int, rest.split())
            if p + n <= len(now):
                new = now[:p] + now[p + n:]
            else:
                out.append("error: position")
        elif c == "replace":
            a, b = rest.split(" ")
            out.append(str(now.count(a)))
            if a in now:
                new = now.replace(a, b)
        elif c == "undo":
            if past:
                future.append(now)
                now = past.pop()
            else:
                out.append("error: nothing to undo")
        elif c == "redo":
            if future:
                past.append(now)
                now = future.pop()
            else:
                out.append("error: nothing to redo")
        elif c == "show":
            out.append(f"[{now}]")
        if new == now and (reading == 2 or reading == 1 and c != "replace"):
            continue
        if new is not None:
            past.append(now)
            future.clear()
            now = new
    return out


def plan(t):
    lines = [l for l in t.split("\n") if l]
    workers, jobs = int(lines[0]), {}
    for l in lines[1:]:
        head, _, needs = l.partition(":")
        n, m = head.split()
        jobs[n] = (int(m), needs.split())
    for n, (_, needs) in jobs.items():
        for x in needs:
            if x not in jobs:
                return [f"error: {n} needs {x}"]
    now, done, taken, busy, out = 0, set(), set(), {}, []
    while True:
        for w in [w for w, (end, _) in busy.items() if end == now]:
            done.add(busy.pop(w)[1])
        ready = sorted(n for n, (_, needs) in jobs.items() if n not in taken and all(x in done for x in needs))
        for w, n in zip([w for w in range(1, workers + 1) if w not in busy], ready):
            busy[w] = (now + jobs[n][0], n)
            taken.add(n)
            out.append(f"{now} {w} {n}")
        if not busy:
            break
        now = min(end for end, _ in busy.values())
    if len(done) < len(jobs):
        return ["error: never ready: " + " ".join(sorted(set(jobs) - done))]
    return out + [f"done at {now}"]


def packets(t):
    t = "".join(t.split())
    if len(t) % 2 or not re.fullmatch("[0-9a-fA-F]*", t):
        return ["error: not hexadecimal"]
    d = bytes.fromhex(t)

    def number(at, end, what):
        n = 0
        for i in range(10):
            if at + i >= end:
                raise Bad("cut off" if what == "length" else "bad number")
            n |= (d[at + i] & 127) << 7 * i
            if d[at + i] < 128:
                if n >> 64:
                    break
                return n, at + i + 1
        raise Bad(f"bad {what}")

    def records(start, end):
        at, out = start, []
        while at < end:
            here = at
            try:
                k = d[at]
                if k not in (1, 2, 3, 4):
                    raise Bad(f"unknown kind {k}")
                n, at = number(at + 1, end, "length")
                if at + n > end:
                    raise Bad("cut off")
                stop = at + n
                if k == 1:
                    v, last = number(at, stop, "number")
                    if last != stop:
                        raise Bad("bad number")
                    out.append(str(v // 2 if v % 2 == 0 else -(v + 1) // 2))
                elif k == 2:
                    try:
                        out.append('"' + d[at:stop].decode() + '"')
                    except UnicodeDecodeError:
                        raise Bad("bad text")
                elif k == 3:
                    out.append("[" + ", ".join(records(at, stop)) + "]")
                else:
                    s = 0
                    for b in d[start:here]:
                        s = (s * 31 + b) % (1 << 32)
                    if n != 4 or int.from_bytes(d[at:stop], "big") != s:
                        raise Bad("bad sum")
                at = stop
            except Bad as x:
                raise SystemError(f"error at {here}: {x}")
        return out

    try:
        return records(0, len(d))
    except SystemError as x:
        return [str(x)]


TASKS = {"1": ("visits", visits), "2": ("cache", cache), "3": ("lisp", lisp), "4": ("editor", editor), "5": ("plan", plan), "6": ("packets", packets)}

R = random.Random(4)


def number_bytes(n):
    out = []
    while True:
        out.append(n & 127 | (128 if n > 127 else 0))
        n >>= 7
        if not n:
            return bytes(out)


def record(d):
    k = R.choice([1, 1, 2, 2, 3, 4]) if d else R.choice([1, 2])
    if k == 1:
        v = R.choice([R.randrange(-200, 200), R.randrange(-I64, I64), I64 - 1, -I64])
        c = number_bytes(2 * v if v >= 0 else -2 * v - 1)
    elif k == 2:
        c = R.choice(["", "a", "zażółć", "€ 5", "😀"]).encode()
    elif k == 3:
        c = many(d - 1)
    else:
        return None
    return bytes([k]) + number_bytes(len(c)) + c


def many(d):
    out = b""
    for _ in range(R.randrange(5)):
        r = record(d)
        if r is None:
            s = 0
            for b in out:
                s = (s * 31 + b) % (1 << 32)
            r = b"\x04\x04" + s.to_bytes(4, "big")
        out += r
    return out


def random_input(t):
    r = R
    if t == "1":
        return "".join(r.choice([f"{r.randrange(9000)} {r.choice('ab')}{r.choice('ab')} /{r.choice('xyz')} {r.choice([r.randrange(99), 4294967295])}"] * 9 + ["", "a b c", "1 a /x -4", "1 a /x +4", "4294967296 a /x 1", "1  /x 5", "1 a /x 5 "]) + "\n" for _ in range(30))
    if t == "2":
        k = lambda: r.choice("abcdefg")
        return f"{r.randrange(1, 6)}\n" + "".join(r.choice([f"put {k()} {r.randrange(-9, 99)}", f"put {k()} {r.randrange(99)}", f"get {k()}", f"drop {k()}", "list"]) + "\n" for _ in range(50))
    if t == "3":
        def e(d, v):
            x = r.randrange(12) if d else r.randrange(2)
            if x == 0 or x == 1 and not v:
                return str(r.choice([0, 1, 2, 5, -3, 10 ** 10, I64 - 1]))
            if x == 1:
                return r.choice(v + ["q"])if r.random() < .1 else r.choice(v)
            n = r.choice("abc")
            if x < 6:
                return f"({r.choice('+-*<')} {e(d - 1, v)} {e(d - 1, v)})"
            if x == 6:
                return f"(if {e(d - 1, v)} {e(d - 1, v)} {e(d - 1, v)})"
            if x < 9:
                return f"(let {n} {e(d - 1, v)} {e(d - 1, v + [n])})"
            if x == 9:
                return f"(fn {n} {e(d - 1, v + [n])})"
            return f"((fn {n} {e(d - 1, v + [n])}) {e(d - 1, v)})"
        out = []
        for _ in range(14):
            s = e(4, ["g"]) if r.random() < .7 else f"(def g {e(3, [])})"
            if r.random() < .12:
                i = r.randrange(len(s))
                s = s[:i] + r.choice(["(", ")", " ", "%", "if "]) + s[i + r.randrange(2):]
            out.append(s)
        return "\n".join(out) + "\n"
    if t == "4":
        w = lambda: "".join(r.choice("abż€ ") for _ in range(r.randrange(1, 5)))
        o = lambda: "".join(r.choice("abż") for _ in range(r.randrange(1, 3)))
        return "".join(r.choice([f"add {w()}", f"insert {r.randrange(9)} {w()}", f"delete {r.randrange(9)} {r.randrange(4)}", f"replace {o()} {o()}", "undo", "undo", "redo", "show", "show"]) + "\n" for _ in range(40))
    if t == "5":
        n = r.randrange(1, 10)
        names = r.sample(["a", "b", "c", "dd", "e", "f", "gg", "h", "i", "z"], n)
        out = [str(r.randrange(1, 5))]
        for i, x in enumerate(names):
            pool = names if r.random() < .08 else names[:i]
            needs = r.sample(pool, r.randrange(min(len(pool), 3) + 1))
            if r.random() < .02:
                needs.append("nobody")
            out.append(f"{x} {r.randrange(1, 9)}:" + "".join(" " + y for y in needs))
        head = out.pop(0)
        r.shuffle(out)
        return "\n".join([head] + out) + "\n"
    d = bytearray(many(3) + many(2))
    if d and r.random() < .5:
        d[r.randrange(len(d))] = r.choice([0, 1, 2, 3, 4, 127, 128, 255])
    return r.choice([d.hex(), d.hex(" ").upper(), d.hex("\n")])+"\n"


HARD = {
    "1": ["", "\n\n", "4294967295 a /p 4294967295\n0 a /p 4294967295\n2 b /p 1", "0 a /B 1\n1800 a /a 1\n3601 a /b 1\n1 żet /ż 1\n"],
    "2": ["1\nput a 1\nput a 2\nput b 3\nget a\nlist\ndrop b\ndrop b\nlist\nput c 9223372036854775807\nlist\n", "3\nput a 1\nput b 2\nput c 3\ndrop b\nput d 4\nput e 5\nlist\nget c\nput f 6\nlist\ndrop f\ndrop c\ndrop e\nlist\nput x 1\nlist"],
    "3": ["-9223372036854775808\n(- -9223372036854775808 1)\n(- 0 -9223372036854775808)\n()\n(def)\n(+ 1 2 3)\n(let if 1 2)\n(+ (def a 1) 2)\n1 2\n(def a 1)\n(def f (fn x (+ x a)))\n(f 1)\n(def a 10)\n(f 1)\n(let a 100 (f 1))\n",
          "(def x y)\nx\n(if 0 y 3)\n(if (fn a a) 1 2)\n(if 5 1 y)\n((fn x (let x (+ x 1) x)) 1)\n(let f (fn n (n n)) (f 3))\n(def count (fn n (if (< n 1) 0 (+ 1 (count (- n 1))))))\n(count 300)\n(def k (fn a (fn b a)))\n((k 1) (k 2))\n   \n(+ y (fn a a))\n(+ (fn a a) y)\n(def fn 1)\nA\n(1)\n(- 5)\n"],
    "4": ["undo\nredo\nshow\nadd  \nshow\nadd ż€😀\ndelete 1 1\nshow\ninsert 3 x\ninsert 4 y\nshow\ninsert 9 z\ndelete 0 0\nundo\nshow\nreplace x xx\nreplace q a\nredo\nundo\nredo\nshow\n",
          "add aaaa\nreplace aa a\nshow\nundo\nshow\nreplace a aa\nshow\nundo\nadd b\nredo\nshow\ninsert 0 a b  c\nshow\nundo\nundo\nundo\nundo\nundo\nredo\nredo\nredo\nredo\nredo\nshow\n"],
    "5": ["1\n", "3\na 1: b\nb 1: a\nc 1: a\nd 1:\n", "1\na 1: a\n", "1\nb 2: x y\na 1: z\n", "4\na 1:\nb 1:\nc 1: a b\nd 5: a\ne 4: c\n", "2\nb 2:\na 2:\nd 1: a\nc 1: b\nB 1: b\n"],
    "6": ["", "1", "0g", "05 00", "ff", "01 00", "01", "02 05 61", "01 02 00 00", "01 0a ffffffffffffffffff01", "01 0a feffffffffffffffff01", "01 0a ffffffffffffffffff02", "01 0b 8080808080808080808000",
          "02 ffffffffffffffffff01 61", "02 ffffffffffffffffff02", "02 80808080808080808080 00", "02 01 80", "02 03 eda080", "02 8100 61", "04 04 00000000 01 01 02 04 04 012abc4b", "04 04 00000001", "04 03 000000",
          "03 06 04 04 00000000", "03 04 01 01 02 05", "03 04 01 02 02", "01 01 02 03 03 02 05 61", "01 02 80", "02 80", "030303010102", "0303 03 01 01"],
}


HERE = os.path.dirname(os.path.abspath(__file__))


def cases():
    global R
    text = open(os.path.join(HERE, "tasks.txt"), encoding="utf-8").read()
    all_ = {}
    for t, (_, model) in TASKS.items():
        part = re.search(rf"(?ms)^{t} \w+\n(.*?)(?=^\d [a-z]+$|\Z)", text)[1]
        given, want = re.search(r"(?ms)^Input:\n(.*?)^Output:\n(.*)", part).groups()
        want = want.rstrip("\n") + "\n"
        assert show(model(given)) == want, (t, show(model(given)))
        R = random.Random(int(t))
        all_[t] = [given] + HARD[t] + [random_input(t) for _ in range(40)]
    return all_


def show(lines):
    return "".join(l + "\n" for l in lines)


REACHES = "fs|net|env|os|path|ptr|ffi|arch|intrinsics"
def right(t, given):
    """Every output that is right."""
    if t == "4":
        return {show(editor(given, r)) for r in range(3)}
    return {show(TASKS[t][1](given))}


FORBIDDEN = re.compile(rf"\b(unsafe|extern|Command|include\w*|asm|global_asm|no_mangle|link_section|macro_rules)\b|\b({REACHES})\s*(::|!)|use\s+std\s+as|#\s*!?\[\s*path|use\s+(::)?std\s*::[^;]*\b({REACHES})\b")


class Judge:
    def __init__(self, opc, fix):
        self.opc, self.fix, self.cases, self.dir = os.path.abspath(opc), fix, cases(), tempfile.mkdtemp(prefix="round4-")
        os.chmod(self.dir, 0o755)  # the program runs as nobody

    def errors(self, text, rust):
        """What the compiler says, and how to run the program."""
        p = os.path.join(self.dir, "program." + ("rs" if rust else "op"))
        with open(p, "w", encoding="utf-8") as f:
            f.write(text)
        if rust:
            e = os.path.join(self.dir, "program")
            c = subprocess.run(["rustc", "--edition", "2024", "-O", "-C", "overflow-checks=on", "-A", "warnings", "-o", e, p], capture_output=True, text=True, cwd=self.dir)
            run = ["setpriv", "--reuid=65534", "--regid=65534", "--clear-groups", "--no-new-privs", "prlimit", "--nproc=64", "--fsize=0", "--as=2000000000", e]
        else:
            if self.fix:
                subprocess.run([self.opc, "fix", p], capture_output=True)
            c = subprocess.run([self.opc, "check", p], capture_output=True, text=True)
            run = [self.opc, "run", p]
        return (c.stdout + c.stderr).replace(self.dir + "/", "") if c.returncode else "", run

    def verdict(self, t, text, rust, more):
        code = re.sub(r"//.*", "", text)
        if rust and (m := FORBIDDEN.search(code)) or not rust and (m := re.search(r"\b(unsafe|extern|std\.fs|std\.net|std\.process)\b", code)):
            return f"not run, because of `{m[0]}`"
        said, run = self.errors(text, rust)
        if said:
            return "does not compile" + ("\n" + said if more else "")
        wrong, first = 0, ""
        for given in self.cases[t]:
            try:
                r = subprocess.run(run, input=given.encode(), capture_output=True, timeout=30, cwd="/tmp")
                got = r.stdout.decode(errors="replace")
                fine, err = r.returncode == 0, r.stderr.decode(errors="replace")
            except subprocess.TimeoutExpired:
                got, fine, err = "", False, "it did not end within 30 s"
            if not fine or got not in right(t, given):
                wrong += 1
                first = first or f"\n  input {given!r}\n  wanted {show(TASKS[t][1](given))!r}\n  got {got!r}\n  {err[:400]}"
        return f"wrong for {wrong} of {len(self.cases[t])}" + (first if more else "") if wrong else "RIGHT"


def programs(path):
    text = open(path, encoding="utf-8").read().replace("\r\n", "\n")
    if (m := re.fullmatch(r"(\d)\.(ax|rs)", os.path.basename(path))):
        return {m[1]: text}
    text = re.sub(r"(?m)^\s*```.*$", "", text)
    parts = re.split(r"(?m)^\s*/{3,4}\s*(\d) ?\w*\s*$|^\s*/{3,4}\s*(notes).*$", text)
    return {parts[i] or parts[i + 1]: parts[i + 2] for i in range(1, len(parts), 3)}


def message(j, found, rust):
    """What an agent gets after its first answer. For Opoka, the certain fixes have been applied before."""
    j.fix = not rust
    parts = []
    for t, (name, _) in TASKS.items():
        v = j.verdict(t, found[t], rust, True) if t in found else "It is missing."
        if v == "RIGHT":
            continue
        kind, _, rest = v.partition("\n")
        if kind == "does not compile":
            parts.append(f"---- {t} {name}: it does not compile ----\n{rest}")
        else:
            m = re.search(r"input (.*)\n  wanted (.*)\n  got (.*)\n  (.*)", rest, re.S)
            given, want, got = (eval(x) for x in m.groups()[:3])
            if "no `fn main()`" in m[4]:
                parts.append(f"---- {t} {name}: it is not finished, and has no `main` ----\n")
                continue
            parts.append(f"---- {t} {name}: it gives a wrong result ----\nInput:\n{given}\nRight:\n{want}\nYours:\n{got}\n{m[4]}")
    fixed = "" if rust else """The compiler has repaired some small mistakes by itself already, so a line below can look a little different from
yours, and the numbers of lines are those of one program alone, without the line `//// ..`. """
    language = "Rust" if rust else "Opoka, the language of the guide at the start of this chat. Write Opoka, not Rust"
    return f"""This is about your programs in {language}.

Your programs were compiled and tried. Those that are not below are right. {fixed}Please correct the ones below. Look also for
other mistakes of the same kind, because a compiler does not always show everything at once.

Give only the corrected programs, each one complete, all in ONE single code block, each after its line `//// NUMBER NAME` as before.

""" + "\n".join(parts)


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--opc", required=True)
    a.add_argument("--fix", action="store_true")
    a.add_argument("--show", action="store_true")
    a.add_argument("--errors", action="store_true", help="write the message that asks for a repair")
    a.add_argument("files", nargs="+")
    a = a.parse_args()
    j = Judge(a.opc, a.fix)
    for path in a.files:
        rust = ".rs" in os.path.basename(path)
        found, right = programs(path), 0
        if a.errors:
            print(message(j, found, rust))
            continue
        for t in TASKS if len(found) > 1 else found:
            v = j.verdict(t, found[t], rust, a.show or a.errors) if t in found else "missing"
            right += v == "RIGHT"
            size = len(found.get(t, "").strip().split("\n"))
            print(f"{os.path.basename(path):24} {t} {TASKS[t][0]:8} {size:4} lines  {v}")
        if len(found) > 1:
            print(f"{os.path.basename(path):24} right: {right} of 6")


if __name__ == "__main__":
    main()
