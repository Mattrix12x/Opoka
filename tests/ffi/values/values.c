// The other side of `values.op`. Every function gives back what it was given, changed in a way that both know.
typedef struct { double x; } One;
typedef struct { One inner[1]; } Nested;
typedef struct { float x, y; } Pair;
typedef struct { int a; signed char b; } Mixed;
typedef struct { long long a[5]; } Large;
typedef union { long long whole; double part; } Either;
typedef struct { __int128 n; } Wide;

One c_one(One v) { v.x += 1; return v; }
Nested c_nested(Nested v, int by) { v.inner[0].x *= by; return v; }
Pair c_pair(Pair v) { Pair r = {v.y, v.x}; v.x = 0; return r; }
Mixed c_mixed(signed char a, Mixed v, unsigned short b) { v.a += a; v.b -= b; return v; }
Large c_large(Large v, float by) { for (int i = 0; i < 5; i++) v.a[i] *= by; return v; }
Either c_either(Either v) { v.whole = -v.whole; return v; }
__int128 c_whole(__int128 a, int by, __int128 b) { return a * by + b; }
Wide c_wide(Wide v) { v.n = -v.n; return v; }

typedef struct { unsigned char a[3]; } Three;
typedef struct { float x; int n; } Both;
typedef struct { double x, y; } Point;
typedef struct { short a; } Short;

Three c_three(Three v) { unsigned char t = v.a[0]; v.a[0] = v.a[2]; v.a[2] = t; return v; }
Both c_both(Both v) { v.x += 1; v.n += 1; return v; }
Point c_point(double by, Point v, float more) { v.x = v.x * by + more; v.y = v.y * by - more; return v; }
Short c_short(Short v) { v.a = -v.a; return v; }
_Bool c_not(_Bool v) { return !v; }
double c_many(int a, double b, float c, long long d, Point e, unsigned char f, Three g, float h, __int128 i, int j) {
    return a + b * 10 + c * 100 + d * 1000 + e.x * 1e4 + e.y * 1e5 + f * 1e6 + g.a[1] * 1e7 + h * 1e8 + (double)i * 1e9 + j * 1e10;
}
int c_calls(int (*f)(int, Both, Large), int n) { return f(n, (Both){2.5f, 7}, (Large){{1, 2, 3, 4, 5}}); }

extern One op_one(One);
extern Pair op_pair(Pair);
extern Large op_large(Large, float);
extern __int128 op_whole(__int128, int, __int128);
extern signed char op_small(signed char, unsigned char);
extern Three op_three(Three);
extern Both op_both(Both);
extern Point op_point(double, Point, float);
extern _Bool op_not(_Bool);
extern double op_many(int, double, float, long long, Point, unsigned char, Three, float, __int128, int);
// How many of the answers are wrong.
int c_asks(void) {
    Pair p = op_pair((Pair){1.5f, 2.5f});
    Large l = op_large((Large){{1, 2, 3, 4, 5}}, 3);
    __int128 big = (__int128)1 << 100;
    return (op_one((One){4}).x != 5) + (p.x != 2.5f || p.y != 1.5f) + (l.a[0] != 3 || l.a[4] != 15)
        + (op_whole(big, -3, 7) != big * -3 + 7) + (op_small(-100, 200) != (signed char)100)
        + (op_three((Three){{1, 2, 3}}).a[0] != 3) + (op_both((Both){1.5f, 6}).n != 7) + (op_point(2, (Point){3, 4}, 0.5f).y != 7.5)
        + (op_not(1) != 0) + (op_many(1, 2, 3, 4, (Point){5, 6}, 7, (Three){{0, 8, 0}}, 9, 1, 2) != c_many(1, 2, 3, 4, (Point){5, 6}, 7, (Three){{0, 8, 0}}, 9, 1, 2));
}
