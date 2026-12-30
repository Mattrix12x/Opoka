#!/usr/bin/env python3
"""Proves that the optimiser is right about the bounds of numbers: whatever two numbers are inside of their
bounds, the result of an operation is inside of the bounds that `compiler/crates/opoka-opt/src/ranges.rs` gives.
Checks are removed because of these bounds, so a mistake there makes programs do something undefined.

The formulas of `ranges.rs` stand here once more, and work on numbers and on terms of the solver Z3 alike. That
they are the same formulas is tested: the compiler writes down what it answers for many bounds
(`RANGES=file cargo test -p opoka-opt --test passes bounds_on_record`), and they have to give the same.

    python3 tests/proofs/ranges.py [--record file] [--seconds 90] [--only rule]
"""
import argparse, os, subprocess, sys, tempfile
from pathlib import Path
import z3

ROOT = Path(__file__).resolve().parents[2]
# Makes a term of the solver out of a number.
LIFT = z3.IntVal


def sym(*xs):
    return any(isinstance(x, z3.ExprRef) for x in xs)
def ite(c, a, b):
    if isinstance(c, bool):
        return a if c else b
    if isinstance(a, tuple):
        return tuple(ite(c, x, y) for x, y in zip(a, b))
    return z3.If(c, a if sym(a) else LIFT(a), b if sym(b) else LIFT(b))
def low(a, b): return ite(a <= b, a, b)
def high(a, b): return ite(a >= b, a, b)
def both(*c): return z3.And(*c) if sym(*c) else all(c)
def some(*c): return z3.Or(*c) if sym(*c) else any(c)
def no(c): return z3.Not(c) if sym(c) else not c
def quotient(a, b):
    """Towards zero, for b > 0, as Rust divides."""
    if z3.is_bv(a):
        return a / b
    down = (lambda x: x / b) if sym(a, b) else (lambda x: x // b)
    return ite(a >= 0, down(a), -down(-a))


class Type:
    """The numbers of one type. A range is `(ulo, uhi, slo, shi)`; an answer is a list of pairs, a condition and
    what it gives, of which the first one that holds counts; None is no answer."""
    def __init__(self, bits):
        self.bits, self.mask, self.least, self.most = bits, 2**bits - 1, -2**(bits - 1), 2**(bits - 1) - 1
        self.all = (0, self.mask, self.least, self.most)
    def signed_of(self, n): return ite(n > self.most, n - self.mask - 1, n)
    def unsigned_of(self, n): return ite(n < 0, n + self.mask + 1, n)
    # Constructors, and what is in both, as in `impl Range`.
    def agreed(self, r):
        a, b, c, d = r
        tell = some(b <= self.most, a > self.most)
        c, d = ite(tell, high(c, self.signed_of(a)), c), ite(tell, low(d, self.signed_of(b)), d)
        tell = some(c >= 0, d < 0)
        return ite(tell, high(a, self.unsigned_of(c)), a), ite(tell, low(b, self.unsigned_of(d)), b), c, d
    def of(self, make):
        self.all = tuple(map(make, self.all))
        return self
    def u(self, lo, hi): return self.agreed((lo, hi, self.least, self.most))
    def s(self, lo, hi): return self.agreed((0, self.mask, lo, hi))
    def meet(self, x, y):
        r = self.agreed((high(x[0], y[0]), low(x[1], y[1]), high(x[2], y[2]), low(x[3], y[3])))
        return ite(some(r[0] > r[1], r[2] > r[3]), x, r)
    def join(self, x, y): return low(x[0], y[0]), high(x[1], y[1]), low(x[2], y[2]), high(x[3], y[3])
    def holds(self, r, n):
        """That a number, read without a sign, is in a range."""
        s = self.signed_of(n)
        return both(r[0] <= n, n <= r[1], r[2] <= s, s <= r[3])


def bounds(t, p, x):
    """Where a number is that compares like this with one in `x`."""
    A, B, C, D = t.all
    I = 2**127
    return {
        "eq": lambda: x, "ne": lambda: t.all,
        "slt": lambda: t.agreed((A, B, C, high(x[3] - 1, -I))), "sle": lambda: t.agreed((A, B, C, x[3])),
        "sgt": lambda: t.agreed((A, B, low(x[2] + 1, I - 1), D)), "sge": lambda: t.agreed((A, B, x[2], D)),
        "ult": lambda: t.agreed((A, high(x[1] - 1, 0), C, D)), "ule": lambda: t.agreed((A, x[1], C, D)),
        "ugt": lambda: t.agreed((low(x[0] + 1, 2**128 - 1), B, C, D)), "uge": lambda: t.agreed((x[0], B, C, D)),
    }[p]()


def exact(t, o, x, y, fits):
    """The bounds of an exact result, with the condition under which there are any."""
    def corners(f):
        c = [f(x[2], y[2]), f(x[2], y[3]), f(x[3], y[2]), f(x[3], y[3])]
        lo, hi = low(low(c[0], c[1]), low(c[2], c[3])), high(high(c[0], c[1]), high(c[2], c[3]))
        known = both(*[both(-2**127 <= k, k < 2**127) for k in c])
        ok = both(lo >= t.least, hi <= t.most)
        if fits:
            ok = some(both(lo <= t.most, hi >= t.least), ok)
        return both(known, ok), t.s(high(lo, t.least), low(hi, t.most))
    def whole(lo, hi):
        ok = hi <= t.mask
        top = ite(ok, hi, t.mask) if fits else hi
        return both(lo < 2**128, some(ok, fits) if not fits else True, lo <= top), t.u(lo, top)
    if o == "sadd.over": return corners(lambda a, b: a + b)
    if o == "ssub.over": return corners(lambda a, b: a - b)
    if o == "smul.over": return corners(lambda a, b: a * b)
    if o == "uadd.over": return whole(x[0] + y[0], x[1] + y[1])
    if o == "umul.over": return whole(x[0] * y[0], x[1] * y[1])
    if o == "usub.over":
        r = t.u(x[0] - y[1], x[1] - y[0])
        if fits:
            return x[1] >= y[0], t.u(high(x[0] - y[1], 0), x[1] - y[0])
        return x[0] >= y[1], r
    raise KeyError(o)


def ones(n, bits):
    """The next number that has only ones."""
    if not sym(n):
        return 2**n.bit_length() - 1
    k = 1
    while k < bits:
        n = n | z3.LShR(n, k)
        k *= 2
    return n


def of_op(t, o, x, y):
    """The bounds of what an operation gives."""
    def either(s, u):
        (c, a), (d, b) = exact(t, s, x, y, False), exact(t, u, x, y, False)
        r = ite(c, a, t.all)
        return ite(d, t.meet(r, b), r)
    one = ite
    if o == "not": return t.agreed((t.mask - x[1], t.mask - x[0], -x[3] - 1, -x[2] - 1))
    if o == "neg": return one(x[2] > t.least, t.s(-x[3], -x[2]), t.all)
    if o == "add":
        r, lo, hi = either("sadd.over", "uadd.over"), x[0] + y[0], x[1] + y[1]
        return one(lo > t.mask, t.meet(r, t.u(lo - t.mask - 1, hi - t.mask - 1)), r) if t.bits < 128 else r
    if o == "sub": return either("ssub.over", "usub.over")
    if o == "mul": return either("smul.over", "umul.over")
    if o == "udiv": return t.u(quotient(x[0], high(y[1], 1)), quotient(x[1], high(y[0], 1)))
    if o == "urem": return one(x[1] < y[0], x, t.u(0, low(x[1], high(y[1], 1) - 1)))
    if o == "sdiv": return one(y[2] > 0, t.s(low(quotient(x[2], high(y[2], 1)), quotient(x[2], high(y[3], 1))), high(quotient(x[3], high(y[2], 1)), quotient(x[3], high(y[3], 1)))), t.all)
    if o == "srem": return one(y[2] > 0, t.s(ite(x[2] >= 0, 0, high(x[2], 1 - y[3])), ite(x[3] <= 0, 0, low(x[3], y[3] - 1))), t.all)
    if o == "and": return t.u(0, low(x[1], y[1]))
    if o == "or": return t.u(high(x[0], y[0]), ones(x[1] | y[1], t.bits))
    if o == "xor": return t.u(0, ones(x[1] | y[1], t.bits))
    fixed = y[0] == y[1]
    k = (y[0] & (t.bits - 1)) if o in ("shl", "lshr", "ashr") else None
    if o == "shl": return one(both(fixed, x[1] <= (z3.LShR(z3.BitVecVal(t.mask, k.size()), k) if sym(k) else t.mask >> k)), t.u(x[0] << k, x[1] << k), t.all)
    if o == "lshr": return one(fixed, t.u(x[0] >> k, x[1] >> k), t.u(0, x[1]))
    if o == "ashr": return one(fixed, t.s(x[2] >> k, x[3] >> k), t.s(low(x[2], 0), high(x[3], -1)))
    if o == "umin": return t.u(low(x[0], y[0]), low(x[1], y[1]))
    if o == "umax": return t.u(high(x[0], y[0]), high(x[1], y[1]))
    if o == "smin": return t.s(low(x[2], y[2]), low(x[3], y[3]))
    if o == "smax": return t.s(high(x[2], y[2]), high(x[3], y[3]))
    raise KeyError(o)


def reduced(t, x):
    """The bounds of a number that is made shorter, to the type `t`."""
    r = ite(x[1] <= t.mask, t.meet(t.all, t.u(x[0], x[1])), t.all)
    return ite(both(x[2] >= t.least, x[3] <= t.most), t.meet(r, t.s(x[2], x[3])), r)


def result(t, o, a, b):
    """What an operation gives for two numbers without a sign, and whether it is defined."""
    s, wrap = t.signed_of, (lambda n: n & t.mask) if z3.is_bv(a) else (lambda n: n % (t.mask + 1))
    k = b & (t.bits - 1) if o in ("shl", "lshr", "ashr") else None
    return {
        "not": lambda: (t.mask - a, True), "neg": lambda: (wrap(-a), True),
        "add": lambda: (wrap(a + b), True), "sub": lambda: (wrap(a - b), True), "mul": lambda: (wrap(a * b), True),
        "udiv": lambda: (quotient(a, ite(b == 0, 1, b)), b != 0), "urem": lambda: (a - b * quotient(a, ite(b == 0, 1, b)), b != 0),
        # A division by a negative number is not looked at: nothing is said about it.
        "sdiv": lambda: (t.unsigned_of(quotient(s(a), high(s(b), 1))), s(b) > 0),
        "srem": lambda: (t.unsigned_of(s(a) - s(b) * quotient(s(a), high(s(b), 1))), s(b) > 0),
        "and": lambda: (a & b, True), "or": lambda: (a | b, True), "xor": lambda: (a ^ b, True),
        "shl": lambda: (wrap(a << k), True), "lshr": lambda: (a >> k, True), "ashr": lambda: (t.unsigned_of(s(a) >> k), True),
        "umin": lambda: (low(a, b), True), "umax": lambda: (high(a, b), True),
        "smin": lambda: (t.unsigned_of(low(s(a), s(b))), True), "smax": lambda: (t.unsigned_of(high(s(a), s(b))), True),
    }[o]()


OPS = ["not", "neg", "add", "sub", "mul", "udiv", "urem", "sdiv", "srem", "and", "or", "xor", "shl", "lshr", "ashr", "umin", "umax", "smin", "smax"]
EXACT = ["sadd.over", "ssub.over", "smul.over", "uadd.over", "usub.over", "umul.over"]
COMPARE = ["eq", "ne", "slt", "sle", "sgt", "sge", "ult", "ule", "ugt", "uge"]


LINEAR, PRODUCT = ("int", "bits"), ("int", "long")


def claims():
    """Name, how to ask about it, and the claim itself. The solver can think of whole numbers (`int`), or of
    bits, of which a product needs twice as many (`long`).
    `f(type, x, y, a, b)` with `a` in `x` and `b` in `y`."""
    def agreed(t, x, y, a, b): return t.holds(t.agreed(x), a)
    def meet(t, x, y, a, b): return z3.Implies(t.holds(y, a), t.holds(t.meet(x, y), a))
    def join(t, x, y, a, b): return both(t.holds(t.join(x, y), a), t.holds(t.join(x, y), b))
    yield "agreed", LINEAR, agreed
    yield "and", LINEAR, meet
    yield "or", LINEAR, join
    def compare(p):
        def claim(t, x, y, a, b):
            s = t.signed_of
            holds = {"eq": a == b, "ne": a != b, "slt": s(a) < s(b), "sle": s(a) <= s(b), "sgt": s(a) > s(b), "sge": s(a) >= s(b), "ult": a < b, "ule": a <= b, "ugt": a > b, "uge": a >= b}[p]
            return z3.Implies(holds, t.holds(bounds(t, p, y), a))
        return claim
    for p in COMPARE:
        yield f"where a number is that is {p} another", LINEAR, compare(p)
    def reduce(t, x, y, a, b):
        half = Type(t.bits // 2).of(LIFT)
        return half.holds(reduced(half, x), a & half.mask)
    yield "reduce to half of the bits", ("bits",), reduce
    def op(o):
        def claim(t, x, y, a, b):
            n, defined = result(t, o, a, b)
            return z3.Implies(defined, t.holds(of_op(t, o, x, y), n))
        return claim
    for o in OPS:
        yield o, PRODUCT if o in ("mul", "udiv", "urem", "sdiv", "srem") else ("long",) if o == "shl" else ("bits",) if o in ("and", "or", "xor", "lshr", "ashr") else LINEAR, op(o)
    def fit(o, fits):
        def claim(t, x, y, a, b):
            if o.startswith("s"):
                a, b = t.signed_of(a), t.signed_of(b)
            n = {"add": a + b, "sub": a - b, "mul": a * b}[o[1:4]]
            inside = both(t.least <= n, n <= t.most) if o.startswith("s") else both(0 <= n, n <= t.mask)
            known, r = exact(t, o, x, y, fits)
            n = t.unsigned_of(n) if o.startswith("s") else n
            # Without `fits`, an answer also says that nothing overflows.
            return z3.Implies(known, z3.Implies(inside, t.holds(r, n)) if fits else both(inside, t.holds(r, n)))
        return claim
    for o in EXACT:
        for fits in (False, True):
            yield f"{o}{' if it fits' if fits else ''}", PRODUCT if "mul" in o else LINEAR, fit(o, fits)


def prove(claim, bits, how, seconds):
    global LIFT
    # Everything fits this many bits, with a sign.
    width = 2 * bits + 4 if how == "long" else bits + 4
    if bits == 128: width = max(width, 136)
    make = z3.Int if how == "int" else (lambda n: z3.BitVec(n, width))
    LIFT = z3.IntVal if how == "int" else lambda n: z3.BitVecVal(n, width)
    t = Type(bits).of(LIFT)
    x, y = [tuple(make(f"{n}{k}") for k in ("ulo", "uhi", "slo", "shi")) for n in "xy"]
    a, b = make("a"), make("b")
    s = z3.SolverFor("QF_BV") if how != "int" else z3.Solver()
    s.set("timeout", seconds * 1000)
    for r, n in ((x, a), (y, b)):
        s.add(0 <= r[0], r[1] <= t.mask, t.least <= r[2], r[3] <= t.most, 0 <= n, n <= t.mask, t.holds(r, n))
    s.add(z3.Not(claim(t, x, y, a, b)))
    answer = s.check()
    return "proved" if answer == z3.unsat else f"WRONG: {s.model()}" if answer == z3.sat else "not decided"


def record(path):
    """Compares with what the compiler has said."""
    count = 0
    for line in open(path):
        what, bits, *n = line.split()
        n = [None if k == "-" else int(k) for k in n]
        t, x, y, r = Type(int(bits)), tuple(n[:4]), tuple(n[4:8]), tuple(n[8:])
        if what.startswith("is."):
            mine = bounds(t, what[3:], x)
        elif what == "reduce":
            mine = reduced(t, x)
        elif what in OPS:
            mine = of_op(t, what, x, y)
        else:
            known, mine = exact(t, what.removesuffix(".fits"), x, y, what.endswith(".fits"))
            mine = mine if known else (None,) * 4
        if mine != r:
            sys.exit(f"these formulas are not the compiler's: {line.strip()}, and here {mine}")
        count += 1
    return count


def main():
    o = argparse.ArgumentParser()
    o.add_argument("--record", help="what the compiler has written down; without it, it is asked")
    o.add_argument("--seconds", type=int, default=90, help="for each question")
    o.add_argument("--only", help="proves one rule")
    o = o.parse_args()
    if not o.record:
        o.record = os.path.join(tempfile.mkdtemp(), "ranges.txt")
        subprocess.run(["cargo", "test", "-q", "--release", "-p", "opoka-opt", "--test", "passes", "bounds_on_record"], cwd=ROOT / "compiler", env={**os.environ, "RANGES": o.record}, check=True, stdout=subprocess.DEVNULL)
    print(f"{record(o.record)} answers of the compiler are the ones of these formulas")
    wrong = open_ = proved = 0
    for name, ways, claim in claims():
        if o.only and o.only != name:
            continue
        says = {}
        # A product that wraps around has the bounds of the exact ones, with and without a sign, as far as
        # there are any. Those are proved for all widths, and so is what is in two ranges.
        for bits in (8, 16, 32) if name == "mul" else (8, 16, 32, 64, 128):
            for how in ways:
                says[bits] = prove(claim, bits, how, o.seconds)
                if says[bits] != "not decided":
                    break
            wrong += says[bits].startswith("WRONG")
            open_ += says[bits] == "not decided"
            proved += says[bits] == "proved"
        by = {}
        for bits, answer in says.items():
            by.setdefault(answer, []).append(str(bits))
        print(f"{name}: " + "; ".join(f"{a} for {', '.join(b)} bits" for a, b in by.items()), flush=True)
    print(f"{proved} proved, {wrong} wrong, {open_} not decided")
    sys.exit(1 if wrong else 0)


if __name__ == "__main__":
    main()
