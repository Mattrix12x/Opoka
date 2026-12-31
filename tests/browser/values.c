// The other side of `values.op`. Every function gives back what it was given, changed in a way that both know.
typedef struct { double x; } One;
typedef struct { One inner[1]; } Nested;
typedef struct { float x, y; } Pair;
typedef struct { int a; signed char b; } Mixed;
typedef struct { long a[5]; } Large;
typedef union { long whole; double part; } Either;
typedef struct { __int128 n; } Wide;

One c_one(One v) { v.x += 1; return v; }
Nested c_nested(Nested v, int by) { v.inner[0].x *= by; return v; }
Pair c_pair(Pair v) { Pair r = {v.y, v.x}; v.x = 0; return r; }
Mixed c_mixed(signed char a, Mixed v, unsigned short b) { v.a += a; v.b -= b; return v; }
Large c_large(Large v, float by) { for (int i = 0; i < 5; i++) v.a[i] *= by; return v; }
Either c_either(Either v) { v.whole = -v.whole; return v; }
__int128 c_whole(__int128 a, int by, __int128 b) { return a * by + b; }
Wide c_wide(Wide v) { v.n = -v.n; return v; }

extern One op_one(One);
extern Pair op_pair(Pair);
extern Large op_large(Large, float);
extern __int128 op_whole(__int128, int, __int128);
extern signed char op_small(signed char, unsigned char);
// How many of the answers are wrong.
int c_asks(void) {
    Pair p = op_pair((Pair){1.5f, 2.5f});
    Large l = op_large((Large){{1, 2, 3, 4, 5}}, 3);
    __int128 big = (__int128)1 << 100;
    return (op_one((One){4}).x != 5) + (p.x != 2.5f || p.y != 1.5f) + (l.a[0] != 3 || l.a[4] != 15)
        + (op_whole(big, -3, 7) != big * -3 + 7) + (op_small(-100, 200) != (signed char)100);
}
