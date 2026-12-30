#!/usr/bin/env python3
"""Judges the answers of round 5, as `round4/judge.py` does for its round, and with the same options. Here are its tasks: a short
program in Python for each, inputs that are hard on purpose, and random ones."""
import importlib.util, os, re

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("base", os.path.join(HERE, "../round4/judge.py"))
base = importlib.util.module_from_spec(spec)
spec.loader.exec_module(base)
I64 = 1 << 63


class Bad(Exception):
    pass


def bills(t):
    b = {}
    for i, l in enumerate(t.split("\n")):
        if not l:
            continue
        head, _, who = l.partition(":")
        name, amount = head.split(" ")
        if not re.fullmatch(r"[0-9]+(\.[0-9][0-9])?", amount):
            return [f"error in line {i + 1}: {amount}"]
        a, _, c = amount.partition(".")
        cents, who = int(a) * 100 + int(c or 0), who.split()
        b[name] = b.get(name, 0) + cents
        for k, w in enumerate(who):
            b[w] = b.get(w, 0) - cents // len(who) - (k < cents % len(who))
    money = lambda n: f"{n // 100}.{n % 100:02}"
    out = [f"{n} {'+' if v > 0 else '-' if v < 0 else ''}{money(abs(v))}" for n, v in sorted(b.items())]
    while any(b.values()):
        debtor, creditor = min(b, key=lambda n: (b[n], n)), min(b, key=lambda n: (-b[n], n))
        x = min(-b[debtor], b[creditor])
        b[debtor] += x
        b[creditor] -= x
        out.append(f"{debtor} pays {creditor} {money(x)}")
    return out


def groups(t):
    kind, *rest = t.split("\n")
    read = int if kind == "numbers" else lambda x: x.encode()
    text = str if kind == "numbers" else lambda x: x.decode()
    joins, out = [], []

    def group(a):
        g = {a}
        more = True
        while more:
            more = False
            for x, y in joins:
                if (x in g) != (y in g):
                    g |= {x, y}
                    more = True
        return g

    for l in rest:
        w = l.split()
        if not w:
            continue
        v = [read(x) for x in w[1:]]
        if w[0] == "join":
            if v[1] in group(v[0]):
                out.append("already")
            else:
                joins.append(v)
                out.append(str(len(group(v[0]))))
        elif w[0] == "same":
            out.append("yes" if v[1] in group(v[0]) else "no")
        elif w[0] == "size":
            out.append(str(len(group(v[0]))))
        elif w[0] == "undo":
            out.append("undone" if joins else "nothing to undo")
            joins = joins[:-1]
        else:
            all_ = sorted({tuple(sorted(group(x))) for j in joins for x in j})
            out += [" ".join(map(text, g)) for g in all_] or ["none"]
    return out


def patterns(t):
    out = []
    for l in t.split("\n"):
        if not l:
            continue
        p, _, text = l.partition(" ")
        try:
            tree = pattern(p)
            ends = after(tree, text, {0})
            out.append(str(max(ends)) if ends else "none")
        except Bad:
            out.append("error: pattern")
    return out


def pattern(p):
    at = 0
    plain = lambda c: len(c) == 1 and c in "abcdefghijklmnopqrstuvwxyz0123456789"
    here = lambda: p[at] if at < len(p) else ""

    def either():
        nonlocal at
        x = row()
        while here() == "|":
            at += 1
            x = ("or", x, row())
        return x

    def row():
        x = part()
        while here() and here() not in "|)":
            x = ("then", x, part())
        return x

    def part():
        nonlocal at
        c = here()
        at += 1
        if plain(c):
            x = ("one", lambda y: y == c)
        elif c == ".":
            x = ("one", lambda y: True)
        elif c == "[":
            no = here() == "^"
            at += no
            m = re.match(r"((?:[a-z0-9](?:-[a-z0-9])?)+)\]", p[at:])
            if not m:
                raise Bad
            at += m.end()
            ranges = [(r[0], r[-1]) for r in re.findall(r"[a-z0-9]-[a-z0-9]|[a-z0-9]", m[1])]
            if any(a > b for a, b in ranges):
                raise Bad
            x = ("one", lambda y: any(a <= y <= b for a, b in ranges) != no)
        elif c == "(":
            x = either()
            if here() != ")":
                raise Bad
            at += 1
        else:
            raise Bad
        if here() and here() in "*+?":
            x = (here(), x)
            at += 1
        return x

    x = either()
    if at < len(p):
        raise Bad
    return x


def after(x, text, starts):
    if x[0] == "one":
        return {s + 1 for s in starts if s < len(text) and x[1](text[s])}
    if x[0] == "or":
        return after(x[1], text, starts) | after(x[2], text, starts)
    if x[0] == "then":
        return after(x[2], text, after(x[1], text, starts))
    first = after(x[1], text, starts)
    if x[0] == "?":
        return first | starts
    all_, new = set(first), first
    while new:
        new = after(x[1], text, new) - all_
        all_ |= new
    return all_ if x[0] == "+" else all_ | starts


def sheet(t):
    cells = {}
    for l in t.split("\n"):
        if l:
            c, _, f = l.partition("=")
            try:
                tree = formula(f)
            except Bad:
                tree = None
            cells[(c.strip()[0], int(c.strip()[1:]))] = tree
    name = lambda c: f"{c[0]}{c[1]}"
    square = lambda e: [(chr(c), n) for c in range(ord(e[1][0]), ord(e[2][0]) + 1) for n in range(e[1][1], e[2][1] + 1)]

    def leads(e):
        if e is None or e[0] == "number":
            return []
        if e[0] == "cell":
            return [e[1]]
        return square(e) if e[0] == "sum" else leads(e[1]) + leads(e[2])

    def circle(c):
        seen, open_ = set(), leads(cells[c])
        while open_:
            x = open_.pop()
            if x == c:
                return True
            if x not in seen:
                seen.add(x)
                open_ += leads(cells.get(x))
        return False

    done = {}

    def value(c):
        if c not in cells:
            return 0
        if c not in done:
            if cells[c] is None:
                done[c] = "syntax"
            elif circle(c):
                done[c] = "circle"
            else:
                try:
                    done[c] = run(cells[c])
                except Bad as x:
                    done[c] = str(x)
        return done[c]

    def fetch(c):
        v = value(c)
        if isinstance(v, str):
            raise Bad(f"needs {name(c)}")
        return v

    def fits(n):
        if not -I64 <= n < I64:
            raise Bad("overflow")
        return n

    def run(e):
        if e[0] == "number":
            return e[1]
        if e[0] == "cell":
            return fetch(e[1])
        if e[0] == "sum":
            n = 0
            for c in square(e):
                n = fits(n + fetch(c))
            return n
        a, b = run(e[1]), run(e[2])
        if e[0] == "/":
            if b == 0:
                raise Bad("division by zero")
            q = abs(a) // abs(b)
            return fits(q if (a < 0) == (b < 0) else -q)
        return fits({"+": a + b, "-": a - b, "*": a * b}[e[0]])

    out = []
    for c in sorted(cells):
        v = value(c)
        out.append(f"{name(c)} error: {v}" if isinstance(v, str) else f"{name(c)} = {v}")
    return out


def formula(f):
    toks, i = [], 0
    while i < len(f):
        if f[i] == " ":
            i += 1
            continue
        m = re.compile(r"[0-9]+|sum|[A-Z][1-9][0-9]?(?![0-9])|[-+*/():]").match(f, i)
        if not m:
            raise Bad
        toks.append(m[0])
        i = m.end()
    toks.append("")

    def take(x):
        if toks[0] != x:
            raise Bad
        toks.pop(0)

    def cell():
        if not re.fullmatch("[A-Z][1-9][0-9]?", toks[0]):
            raise Bad
        x = toks.pop(0)
        return x[0], int(x[1:])

    def value():
        x = toks[0]
        if x.isdigit():
            if int(x) >= I64:
                raise Bad
            toks.pop(0)
            return "number", int(x)
        if x == "(":
            toks.pop(0)
            e = added()
            take(")")
            return e
        if x == "sum":
            toks.pop(0)
            take("(")
            a = cell()
            take(":")
            b = cell()
            take(")")
            if a[0] > b[0] or a[1] > b[1]:
                raise Bad
            return "sum", a, b
        return "cell", cell()

    def many(signs, part):
        e = part()
        while toks[0] and toks[0] in signs:
            e = (toks.pop(0), e, part())
        return e

    times = lambda: many("*/", value)
    added = lambda: many("+-", times)
    e = added()
    take("")
    return e


def pipes(t):
    lines = t.split("\n")
    steps, text = lines[0].split(" | "), lines[1:]
    if text and text[-1] == "":
        text.pop()
    saved, todo = set(), []
    takes = {"upper": [0], "backwards": [0], "sort": [0, 1], "unique": [0], "with": [1], "without": [1], "replace": [2], "first": [1], "last": [1], "number": [0], "count": [0], "save": [1], "add": [1]}
    for k, s in enumerate(steps):
        name, *w = s.split(" ")
        ok = len(w) in takes.get(name, []) and all(w)
        if ok and w and name in ("sort", "first", "last"):
            ok = bool(re.fullmatch("[0-9]+", w[0])) and 1 <= int(w[0]) <= 999999
        if ok and name == "add":
            ok = w[0] in saved
        if not ok:
            return [f"error: step {k + 1}"]
        if name == "save":
            saved.add(w[0])
        todo.append((name, w))
    kept, v = {}, text
    for name, w in todo:
        if name == "upper":
            v = [re.sub("[a-z]", lambda m: m[0].upper(), l) for l in v]
        elif name == "backwards":
            v = [l[::-1] for l in v]
        elif name == "sort":
            word = lambda l: [x.encode() for x in l.split(" ") if x][int(w[0]) - 1:][:1]
            v = sorted(v, key=word if w else str.encode)
        elif name == "unique":
            v = list(dict.fromkeys(v))
        elif name in ("with", "without"):
            v = [l for l in v if (w[0] in l) == (name == "with")]
        elif name == "replace":
            v = [l.replace(*w) for l in v]
        elif name == "first":
            v = v[:int(w[0])]
        elif name == "last":
            v = v[-int(w[0]):]
        elif name == "number":
            v = [f"{i + 1}: {l}" for i, l in enumerate(v)]
        elif name == "count":
            v = [str(len(v))]
        elif name == "save":
            kept[w[0]] = v
        else:
            v = v + kept[w[0]]
    return v


def changes(t):
    lines = t.split("\n")
    if lines[-1] == "":
        lines.pop()
    m = lines.index("====")
    a, b = lines[:m], lines[m + 1:]
    most = [[0] * (len(b) + 1) for _ in range(len(a) + 1)]
    for i in reversed(range(len(a))):
        for j in reversed(range(len(b))):
            most[i][j] = most[i + 1][j + 1] + 1 if a[i] == b[j] else max(most[i + 1][j], most[i][j + 1])
    i = j = 0
    all_ = []
    while i < len(a) or j < len(b):
        if i < len(a) and j < len(b) and a[i] == b[j]:
            all_.append(("=", a[i]))
            i, j = i + 1, j + 1
        elif i < len(a) and most[i + 1][j] == most[i][j]:
            all_.append(("-", a[i]))
            i += 1
        else:
            all_.append(("+", b[j]))
            j += 1
    out, same = [], 0
    for k, (s, l) in enumerate(all_ + [("", "")]):
        if s == "=" and all(x[0] == "=" for x in all_[max(k - 1, 0):k + 2]):
            same += 1
            continue
        if same:
            out.append(f"({same} the same)")
            same = 0
        if s:
            out.append(f"{s} {l}")
    n = lambda s: sum(x[0] == s for x in all_)
    return out + [f"kept={n('=')} removed={n('-')} added={n('+')}"]


def random_input(t):
    r = base.R
    many = lambda n, f: "".join(f() + "\n" for _ in range(n))
    if t == "1":
        names = ["ann", "bob", "cat", "dan", "eve"]
        amount = lambda: r.choice([str(r.randrange(100)), f"{r.randrange(50)}.{r.randrange(100):02}", f"{r.randrange(3)}.{r.randrange(100):02}", "999999999999.99"] * 9 + (["1.5", "1.", ".50", "-1", "1,00", "1.005"] if r.random() < .1 else []))
        return many(r.randrange(12), lambda: r.choice(["", *[f"{r.choice(names)} {amount()}: {' '.join(r.sample(names, r.randrange(1, 6)))}"] * 7]))
    if t == "2":
        texts = r.random() < .5
        x = lambda: r.choice(["a", "b", "ab", "Z", "ż", "10", "9", "c", "d"] if texts else ["-10", "-9", "0", "3", "20", "100", "9", "8", "7", "-9223372036854775808"])
        return ("texts" if texts else "numbers") + "\n" + many(40, lambda: r.choice([f"join {x()} {x()}"] * 4 + [f"same {x()} {x()}", f"size {x()}", "undo", "undo", "list"]))
    if t == "3":
        def p(d):
            k = r.randrange(9) if d else r.randrange(3)
            if k < 2:
                return r.choice("ab1")
            if k == 2:
                return r.choice([".", "[ab]", "[^a]", "[a-c1]", "[^0-9]", "[0-z]"])
            if k < 6:
                return p(d - 1) + p(d - 1)
            if k == 6:
                return f"({p(d - 1)}|{p(d - 1)})"
            return f"({p(d - 1)})" + r.choice("*+?")
        def line():
            s = p(4) + r.choice(["", "", "|" + p(2)])
            if r.random() < .2:
                i = r.randrange(len(s) + 1)
                s = s[:i] + r.choice(["(", ")", "*", "|", "[", "]", "-", "^", "ż", "A", ""]) + s[i + r.randrange(2):]
            return (s or "a") + r.choice(["", " " + "".join(r.choice("aaabbb1cż") for _ in range(r.randrange(1, 14)))])
        return many(25, line)
    if t == "4":
        cell = lambda: r.choice("ABCD") + str(r.choice([1, 2, 3, 9, 10]))
        def f(d):
            k = r.randrange(9) if d else r.randrange(4)
            if k == 0:
                return str(r.choice([0, 1, 2, 7, 100, I64 - 1]))
            if k < 3:
                return cell()
            if k == 3:
                return r.choice(["sum(A1:A3)", "sum(B2:C3)", "sum( C1 : D10 )", "3", "4", "5"])
            if k == 8:
                return f"({f(d - 1)})"
            return f(d - 1) + r.choice(["+", " + ", " - ", " * ", "/", " / "]) + f(d - 1)
        def line():
            s = f(r.randrange(3))
            if r.random() < .1:
                i = r.randrange(len(s) + 1)
                s = s[:i] + r.choice(["(", ")", "-", " ", "A", "0", "a", ":", "sum"]) + s[i:]
            return r.choice([f"{cell()} = {s}"] * 9 + [""])
        return many(r.randrange(1, 14), line)
    if t == "5":
        step = lambda: r.choice(["upper", "backwards", "sort", "sort 1", "sort 2", "sort 3", "unique", "with a", "without b", "with an", "replace a b", "replace a xaa", "replace an ż", "first 3", "last 4", "last 1", "number", "count", "save x", "add x", "save y", "add y"] * 5 + ["first 0", "last", "sort x", "sort 1 2", "Upper", "with", "replace a", "first -1", "first +1", "first 1000000", "last 007"])
        good = r.random() < .8
        steps = [step() for _ in range(r.randrange(1, 7))]
        if good:
            steps = ["save x", "save y"][:r.randrange(3)] + steps
        w = lambda: r.choice(["an", "banana", "a", "B", "żaba", "10", "9", "", "b"])
        return " | ".join(steps) + "\n" + many(r.randrange(10), lambda: " ".join(w() for _ in range(r.randrange(4))))
    l = lambda: r.choice(["a", "b", "c", "d e", ""])
    a = [l() for _ in range(r.randrange(16))]
    b = list(a) if r.random() < .7 else [l() for _ in range(r.randrange(16))]
    for _ in range(r.randrange(5)):
        i = r.randrange(len(b) + 1)
        b[i:i + r.randrange(3)] = [l() for _ in range(r.randrange(2))]
    return "".join(x + "\n" for x in a + ["===="] + b)


HARD = {
    "1": ["", "\n\n", "ann 1.00: bob\n\nbob 1.0: ann\ncat x: ann\n", "ann 1.00: ann\n", "a 0: b\n", "a 0.02: a b c\nb 0.01: c a\n", "d 1: a\nd 1: b\ne 1: c\ne 1: a\n", "a 999999999999.99: b c d e f g h\n" * 3, "a 00012.05: b\n", "a 1.00.00: b\n"],
    "2": ["texts\nlist\nundo\nsame a a\nsame a b\nsize a\nlist\njoin a b\njoin c d\njoin b c\njoin a d\nundo\nsame a c\njoin e a\nsize b\nundo\nundo\nundo\nundo\nlist\n", "numbers\njoin 9223372036854775807 -9223372036854775808\njoin 1 2\njoin 3 4\njoin 1 3\njoin 10 2\njoin 10 9223372036854775807\nlist\nundo\nlist\nsize 4\n",
          "texts\n" + "".join(f"join x{i} x{i + 1}\n" for i in range(200)) + "same x0 x200\nsize x77\nlist\n" + "undo\n" * 100 + "same x0 x100\nsame x0 x101\nlist\n"],
    "3": ["()\n|\na|\n|a\na||b\na**\na*?\n*\n[]\n[^]\n[a-]\n[-a]\n[b-a] a\n[a-a] a\n[a-c-e] a\n[a\na]\n)\n(a))\nA A\nż ż\n[ż] ż\n. ż\n.\n[^^] a\n[a^] a\n[9-a] a\n[z-9] a\na-b a\n",
          "(a|b)*c ababac\n((a*)*)* aaa\n(a?)+ b\n(a?)+\n(a|ab)(c|bcd)(d*) abcd\na|b* bbb\nab|cd* cddd\n(.*)(.*)(.*)(.*)(.*)x " + "a" * 60 + "\n(a|a)*b " + "a" * 60 + "\n(a?a?)*b " + "a" * 50 + "\n((a+)+)+ " + "a" * 40 + "ż\n[^a-z]* żŻ1A😀b\n(((((((a))))))) a\n"],
    "4": ["A1 = 9223372036854775807\nA2 = A1 + 1\nA3 = 0 - A1 - 1\nA4 = A3 / (0 - 1)\nA5 = A3 - 1\nA6 = A1 * 2\nA7 = 9223372036854775808\nA8 = (0-7)/2\nA9 = 7/(0-2)\nA10 = sum(A1:A3)\nB2 = sum(A1:A1) + 0\n", "A1 = A1\nA2 = 0 * A1\nB1 = B2\nB2 = B3 +\nC1 = sum(A1:C1)\nD1 = sum(A3:B3)\nD2 = 1/0 + A1\nD3 = A1 + 1/0\nZ99 = Z98\n",
          "A1 = \nA2 = ()\nA3 = 1 2\nA4 = (1\nA5 = 1)\nA6 = A0\nA7 = A100\nA8 = A01\nA9 = a1\nB1 = sum(B2:A3)\nB2 = sum(A3:A2)\nB3 = sum(A1)\nB4 = sum\nB5 = 1 + + 2\nB6 = +1\nB7 = 00012\nB8 = 1:2\nB9 = sum ( A20 : A21 )\nC1 = 1 - 2 - 3\nC2 = 100 / 7 / 2 * 3\nC3 = A 1\nC4 = 2(3)\nC5 = 12A1\nC6 = AB1\n",
          "A1 = B1\nB1 = C1\nC1 = B1\nD1 = A1\nE1 = 1\nE1 = E1\nE1 = 2\nF1 = (((((((E1)))))))\nF2 = E1*E1\n", ""],
    "5": ["upper\n", "count\n", "count | count\na\nb\n", "first 1\n\n", "number\n\n\n", "add x\na\n", "save x | add y | nothing\na\n", "save x | upper | save x | add x\na\n", "sort 2\nb 2\na\nc 1\n  d  1\n\n", "with a |upper\na\n", "upper | \na\n", "\na\n", "upper  | sort\na\n", "replace aa a\naaaaa\n", "backwards\nżółw 😀\n", "last 999999\na\n", "with | \n", "first 0001\na\nb\n"],
    "6": ["====\n", "a\n====\n", "====\n\n", "a\nb\nc\n====\na\nb\nc\n", "a\n====\nb\n", "a\nb\n====\nb\na\n", "a\nb\nc\n====\nc\na\nb\n", "\n\n====\n\n", "a\nb\nc\na\nb\nb\na\n====\nc\nb\na\nb\na\nc\n", "1\n2\n3\n4\n5\n6\n7\n====\n1\n2\n3\nx\n4\n5\n6\n7\n", "x\na\nb\nc\ny\n====\na\nb\nc\n", "===\n= a\n====\n=====\n= a\n"],
}

base.HERE, base.TASKS, base.HARD, base.random_input = HERE, {str(i + 1): (f.__name__, f) for i, f in enumerate([bills, groups, patterns, sheet, pipes, changes])}, HARD, random_input
base.right = lambda t, given: {base.show(base.TASKS[t][1](given))}

if __name__ == "__main__":
    base.main()
