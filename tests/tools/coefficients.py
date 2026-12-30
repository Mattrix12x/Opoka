#!/usr/bin/env python3
"""Calculates the constants of `stdlib/core/src/math.op`: polynomials that are close to a function on an interval, and
parts of numbers such as pi.

    python3 tests/tools/coefficients.py

It needs `mpmath`.
"""

from mpmath import mp, mpf, chebyfit, exp, log, sin, cos, atan, pi, sqrt, floor, nstr

mp.prec = 300


def double(x):
    """The nearest number with 53 bits, as it is written."""
    return repr(float(x))


def parts(name, x, bits=None):
    """`x` as a sum of two numbers, the first one perhaps with fewer bits."""
    hi = mpf(float(x))
    if bits:
        e = mp.frexp(x)[1]
        hi = floor(x * mpf(2) ** (bits - e)) / mpf(2) ** (bits - e)
    print(f"{name}: {double(hi)}, {double(x - hi)}")


def poly(name, f, a, b, n):
    """The coefficients of a polynomial for `f` between `a` and `b`, the highest first, and how far it is off."""
    c, err = chebyfit(f, [mpf(a), mpf(b)], n, error=True)
    print(f"{name} (off by {nstr(err, 3)}): [{', '.join(double(x) for x in c)}]")


def exp_rest(r):
    if abs(r) < mpf(2) ** -60:
        return mpf(1) / 6
    return (exp(r) - 1 - r - r * r / 2) / r**3


poly("EXP", exp_rest, -0.3467, 0.3467, 10)


def ln_rest(z):
    if z < mpf(2) ** -60:
        return mpf(2) / 5
    s = sqrt(z)
    return (log((1 + s) / (1 - s)) / s - 2 - 2 * z / 3) / z**2


poly("LN", ln_rest, 0, 0.02944, 8)


def sin_rest(z):
    if z < mpf(2) ** -60:
        return -mpf(1) / 6
    r = sqrt(z)
    return (sin(r) - r) / r**3


def cos_rest(z):
    if z < mpf(2) ** -60:
        return mpf(1) / 24
    r = sqrt(z)
    return (cos(r) - 1 + z / 2) / z**2


poly("SIN", sin_rest, 0, 0.6169, 7)
poly("COS", cos_rest, 0, 0.6169, 7)


def atan_rest(z):
    if z < mpf(2) ** -60:
        return -mpf(1) / 3
    r = sqrt(z)
    return (atan(r) - r) / r**3


poly("ATAN", atan_rest, 0, (mpf(1) / 15) ** 2, 6)
parts("LN2", log(2), 33)
parts("INV_LN2", 1 / log(2))
parts("INV_LN10", 1 / log(10))
parts("THIRDS", mpf(2) / 3)
print("ANGLES:", ", ".join(f"({double(atan(mpf(i) / 8))}, {double(atan(mpf(i) / 8) - mpf(float(atan(mpf(i) / 8))))})" for i in range(9)))
parts("HALF_PI", pi / 2)
parts("PI", pi)
mp.prec = 1500
print("2 / pi, 64 bits each:", ", ".join(hex(int(floor(2 / pi * mpf(2) ** (64 * (i + 1)))) % 2**64) for i in range(20)))
x, at = pi / 2, 0
for i in range(3):
    p = floor(x * mpf(2) ** (32 + at)) / mpf(2) ** (32 + at)
    print(f"HALF_PI {i}: {double(p)}")
    assert mpf(float(p)) == p
    x, at = x - p, at + 33
print(f"HALF_PI rest: {double(x)}")

mp.prec = 300


def ln1p_rest(r):
    if abs(r) < mpf(2) ** -60:
        return mpf(1) / 3
    return (log(1 + r) - r + r * r / 2) / r**3


poly("LN1P", ln1p_rest, -mpf(1) / 63, mpf(1) / 63, 8)
# For 64 parts of the numbers from the root of 1/2 to that of 2: a number near the inverse of the middle, with few digits,
# and what has to be added to the logarithm after a multiplication with it. Where 1 is, the number is 1.
import struct

print("INVERSES:")
start = 0x3FE6A09E667F3BCD
for i in range(64):
    a, b = (struct.unpack("<d", struct.pack("<Q", start + (k << 46)))[0] for k in (i, i + 1))
    c = 1.0 if a <= 1.0 <= b else round(256 / ((a + b) / 2)) / 256
    t = -log(mpf(c))
    if abs(max(c * a - 1, 1 - c * a, c * b - 1, 1 - c * b)) > 1 / 63:
        raise SystemExit(f"{i} is too far off")
    print(f"    ({c!r}, Two(hi: {float(t)!r}, lo: {float(t - mpf(float(t)))!r})),")
