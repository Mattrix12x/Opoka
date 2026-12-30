#!/usr/bin/env python3
"""Writes an Opoka test program whose expected results come from Python's exact integers.

    arithmetic.py [--seed N] [--count N] [--widths N,N...] > FILE

tests/run/arithmetic.op was written with --count 1 --widths 1,7,8,13,32,64,65,128.

Every operation of TYP-6 and TYP-7 is applied to random values and to the values at the edges, for
integer types of many widths, once with both operands unknown to the compiler and once with a literal
on the right.
"""
import argparse
import random

WIDTHS = [1, 2, 3, 7, 8, 9, 13, 16, 17, 24, 31, 32, 33, 48, 63, 64, 65, 96, 100, 127, 128]


class Type:
    def __init__(self, signed, bits):
        self.signed, self.bits = signed, bits
        self.name = f"{'i' if signed else 'u'}{bits}"
        self.min = -(1 << (bits - 1)) if signed else 0
        self.max = (1 << (bits - 1)) - 1 if signed else (1 << bits) - 1

    def wrap(self, v):
        v &= (1 << self.bits) - 1
        return v - (1 << self.bits) if self.signed and v >> (self.bits - 1) else v

    def fits(self, v):
        return self.min <= v <= self.max

    def clamp(self, v):
        return max(self.min, min(self.max, v))


def divide(a, b):
    q = abs(a) // abs(b)
    return q if (a < 0) == (b < 0) else -q


def exact(op, a, b, t):
    """The mathematical result, or None where there is none."""
    if op == "add":
        return a + b
    if op == "sub":
        return a - b
    if op == "mul":
        return a * b
    if op in ("div", "rem"):
        if b == 0:
            return None
        q = divide(a, b)
        return q if op == "div" else a - q * b
    amount = b
    if not 0 <= amount < t.bits:
        return None
    return t.wrap(a << amount) if op == "shl" else a >> amount


def option(v):
    return "Option.none" if v is None else f"Option.some({v})"


def cases(t):
    """The methods: name, type of the result, and the expected text for two operands or None if it traps."""
    out = []
    for op in ("add", "sub", "mul", "div", "rem", "shl", "shr"):
        overflows = op in ("div", "rem")

        def checked(a, b, op=op, overflows=overflows):
            v = exact(op, a, b, t)
            if overflows and v is not None and a == t.min and b == -1 and t.signed:
                v = None
            return option(v if v is None or t.fits(v) else None)

        out.append((f"checked_{op}", f"Option[{t.name}]", checked))

        def wrapping(a, b, op=op):
            if op in ("shl", "shr"):
                if b < 0:
                    b &= (1 << t.bits) - 1
                b %= t.bits
            v = exact(op, a, b, t)
            return None if v is None else str(t.wrap(v))

        out.append((f"wrapping_{op}", t.name, wrapping))
        if op in ("add", "sub", "mul"):
            out.append((f"saturating_{op}", t.name, lambda a, b, op=op: str(t.clamp(exact(op, a, b, t)))))

            def overflowing(a, b, op=op):
                v = exact(op, a, b, t)
                return f"({t.wrap(v)}, {'false' if t.fits(v) else 'true'})"

            out.append((f"overflowing_{op}", f"({t.name}, bool)", overflowing))
    out.append(("min", t.name, lambda a, b: str(min(a, b))))
    out.append(("max", t.name, lambda a, b: str(max(a, b))))

    def floor(a, b, rem):
        if b == 0 or t.signed and a == t.min and b == -1:
            return None
        return str(a % b if rem else a // b)

    out.append(("div_floor", t.name, lambda a, b: floor(a, b, False)))
    out.append(("rem_floor", t.name, lambda a, b: floor(a, b, True)))
    return out


OPERATORS = {"add": "+", "sub": "-", "mul": "*", "div": "/", "rem": "%", "shl": "<<", "shr": ">>"}


def operator(op, t):
    def value(a, b):
        v = exact(op, a, b, t)
        if op in ("div", "rem") and t.signed and a == t.min and b == -1:
            return None
        return None if v is None or not t.fits(v) else str(v)

    return value


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--count", type=int, default=5, help="random pairs for each operation")
    p.add_argument("--widths", type=lambda s: [int(w) for w in s.split(",")], default=WIDTHS)
    args = p.parse_args()
    rng = random.Random(args.seed)
    print(f"//! Written by tests/tools/arithmetic.py --seed {args.seed} --count {args.count}\n//! --widths {','.join(map(str, args.widths))}. The expected results were calculated with exact\n//! integers.\n")
    for signed in (True, False):
        for bits in args.widths:
            t = Type(signed, bits)
            edges = sorted({t.min, t.max, 0, t.wrap(-1), t.wrap(1), t.clamp(2), t.clamp(bits - 1), t.clamp(bits), t.wrap(1 << (bits // 2))})

            def pick():
                kind = rng.random()
                if kind < 0.45:
                    return rng.choice(edges)
                if kind < 0.7:
                    return t.clamp(rng.randint(-20, 20))
                return t.wrap(rng.getrandbits(bits))

            functions, checks = [], []

            def add(name, ret, body, value, traps):
                effects = "" if traps else " effects []"
                functions.append(f"fn {name}(a: {t.name}, b: {t.name}){effects} -> {ret} {{\n    return {body('b')};\n}}\n")
                done = 0
                for attempt in range(8 * args.count):
                    a, b = pick(), pick()
                    v = value(a, b)
                    if v is None:
                        continue
                    checks.append(f"assert({name}({a}, {b}) == {v});")
                    done += 1
                    if done == args.count:
                        break
                a, b = pick(), pick()
                v = value(a, b)
                if v is not None:
                    # The operand is known: the compiler may take another way.
                    functions.append(f"fn {name}_known(a: {t.name}) -> {ret} {{\n    return {body(b if b >= 0 else f'({b})')};\n}}\n")
                    checks.append(f"assert({name}_known({a}) == {v});")

            for name, ret, value in cases(t):
                traps = value(t.clamp(1), 0) is None or name in ("div_floor", "rem_floor")
                add(f"{t.name}_{name}", ret, lambda b, name=name: f"a.{name}({b})".replace("((", "(").replace("))", ")"), value, traps)
            for op, sign in OPERATORS.items():
                add(f"{t.name}_{op}", t.name, lambda b, sign=sign: f"a {sign} {b}".replace("(", "").replace(")", ""), operator(op, t), True)
            for name, sign, value in (
                ("and", "&", lambda a, b: str(t.wrap(a & b))),
                ("or", "|", lambda a, b: str(t.wrap(a | b))),
                ("xor", "^", lambda a, b: str(t.wrap(a ^ b))),
            ):
                add(f"{t.name}_{name}", t.name, lambda b, sign=sign: f"a {sign} {b}".replace("(", "").replace(")", ""), value, True)
            for name, sign, value in (("less", "<", lambda a, b: a < b), ("same", "==", lambda a, b: a == b), ("at_least", ">=", lambda a, b: a >= b)):
                add(f"{t.name}_{name}", "bool", lambda b, sign=sign: f"a {sign} {b}".replace("(", "").replace(")", ""), lambda a, b, value=value: "true" if value(a, b) else "false", True)

            def unary(name, ret, body, value):
                functions.append(f"fn {t.name}_{name}(a: {t.name}) -> {ret} {{\n    return {body};\n}}\n")
                for a in edges + [pick() for _ in range(args.count)]:
                    v = value(a)
                    if v is not None:
                        checks.append(f"assert({t.name}_{name}({a}) == {v});")

            pattern = lambda a: a & ((1 << bits) - 1)
            unary("not", t.name, "~a", lambda a: t.wrap(~a))
            unary("ones", "u32", "a.count_ones()", lambda a: bin(pattern(a)).count("1"))
            unary("leading", "u32", "a.leading_zeros()", lambda a: bits - pattern(a).bit_length())
            unary("trailing", "u32", "a.trailing_zeros()", lambda a: bits if pattern(a) == 0 else (pattern(a) & -pattern(a)).bit_length() - 1)
            unary("wrapping_neg", t.name, "a.wrapping_neg()", lambda a: t.wrap(-a))
            unary("checked_neg", f"Option[{t.name}]", "a.checked_neg()", lambda a: option(-a if t.fits(-a) else None))
            for by in sorted({1, bits - 1, bits + 3}):
                k = by % bits
                unary(f"left_{by}", t.name, f"a.rotate_left({by})", lambda a, k=k: t.wrap(pattern(a) << k | pattern(a) >> (bits - k)))
                unary(f"right_{by}", t.name, f"a.rotate_right({by})", lambda a, k=k: t.wrap(pattern(a) >> k | pattern(a) << (bits - k)))
            if signed:
                unary("neg", t.name, "-a", lambda a: -a if t.fits(-a) else None)
                unary("abs", t.name, "a.abs()", lambda a: abs(a) if t.fits(abs(a)) else None)
                unary("unsigned_abs", f"u{bits}", "a.unsigned_abs()", lambda a: abs(a))
            for f, into in (("f64", 53), ("f32", 24)):
                import struct

                def rounded(a, f=f):
                    # Python rounds correctly from exact integers to doubles; to floats through a fraction.
                    x = float(a) if f == "f64" else nearest32(a)
                    return x

                unary(f"to_{f}", f, f"{f}.round_from(a)" if bits - signed > into else f"{f}.from(a)", lambda a, r=rounded: literal(r(a)))
            for o in [Type(s, w) for s in (True, False) for w in rng.sample(WIDTHS, 2)]:
                unary(f"truncate_{o.name}", o.name, f"{o.name}.truncate(a)", lambda a, o=o: o.wrap(a))
                unary(f"saturate_{o.name}", o.name, f"{o.name}.saturate(a)", lambda a, o=o: o.clamp(a))
                unary(f"try_{o.name}", f"Option[{o.name}]", f"{o.name}.try_from(a)", lambda a, o=o: option(a if o.fits(a) else None))
            print("\n".join(functions))
            for i in range(0, len(checks), 100):
                print(f"@test\nfn test_{t.name}_{i // 100}() {{")
                for c in checks[i : i + 100]:
                    print(f"    {c}")
                print("}\n")


def nearest32(a):
    """The f32 nearest to an integer, ties to even."""
    if a == 0:
        return 0.0
    sign, a = (-1, -a) if a < 0 else (1, a)
    shift = a.bit_length() - 24
    if shift <= 0:
        return float(sign * a)
    q, r = a >> shift, a & ((1 << shift) - 1)
    half = 1 << (shift - 1)
    if r > half or r == half and q & 1:
        q += 1
    v = q << shift
    return sign * (float(v) if v < 1 << 128 else float("inf"))


def literal(x):
    if x == float("inf"):
        return "f32.INFINITY"
    text = repr(x)
    if "e" in text:
        m, e = text.split("e")
        text = f"{m if '.' in m else m + '.0'}e{int(e)}"
    return text


if __name__ == "__main__":
    main()
