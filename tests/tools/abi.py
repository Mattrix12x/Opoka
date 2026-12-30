#!/usr/bin/env python3
"""Compares how Opoka and C lay out and pass values, with random types and signatures.

Each round makes one program in two files, one in Opoka and one in C, with random structs, unions, packed structs,
enums and enums with payloads. For each type, the two compare its size and its alignment, and each reads a value
through a pointer that the other has written. For each random signature, Opoka calls a function in C and C calls one
in Opoka, Opoka calls its own function by the rules of C, and it calls one of them through a pointer. Variadic
functions are in C, and Opoka calls them.

Whoever gets a value adds up everything in it, and compares the sum with that of the value that the other side has
made from the same number. Functions in C change their parameters at the end, which nobody else may notice.

GCC and Clang do not agree about everything: Clang leaves a register empty behind a number of 128 bits that did not
fit into it. So the two are compared with each other first, and what they do differently is only tried with GCC.
If one of the compilers is not there, the other is enough.

    python3 tests/tools/abi.py --opc compiler/target/release/opc --seed 1 --rounds 5 --count 100
    python3 tests/tools/abi.py --opc ... --target aarch64-linux
"""

import argparse
import os
import random
import shutil
import subprocess
import sys
import tempfile

FACTOR = 0x9E3779B97F4A7C15

# Types that are the same in every program: a choice, a choice in one byte, and a pointer to a function, or none.
Opoka = """use core.ptr.Ptr;
use core.ptr.PtrMut;
use std.io;

@layout(c)
@derive(Copy, Clone)
pub enum Few {
    first,
    second,
    third,
}

@layout(tag(u8))
@derive(Copy, Clone)
pub enum Byte {
    zero,
    @discriminant(200)
    other,
}

pub type Call = Option[extern "c" fn(i32) effects [] -> i32];

@export("twice")
pub extern "c" fn twice(n: i32) effects [] -> i32 {
    return n.wrapping_mul(2);
}

extern "c" {
    fn thrice() effects [] -> extern "c" fn(i32) effects [] -> i32;

    fn left_out(signature: u32) effects [io] -> bool;
}

fn some_call(x: u64) effects [] -> Call {
    if x < 4 {
        return Option.none;
    }
    if x < 8 {
        return Option.some(twice);
    }
    unsafe("it only gives the address of a function") {
        return Option.some(thrice());
    }
}

fn called(f: Call) effects [] -> u64 {
    match f {
        Option.some(g) => {
            unsafe("both functions only calculate") {
                return u64.truncate(g(20));
            }
        }
        Option.none => { return 3; }
    }
}

fn tried(signature: u32) effects [io] -> bool {
    unsafe("it looks up the signature in a table for all of them") {
        return not left_out(signature);
    }
}

fn some_few(x: u64) effects [] -> Few {
    return x < 5 ? Few.first : (x < 9 ? Few.second : Few.third);
}

fn few(v: Few) effects [] -> u64 {
    match v {
        Few.first => { return 0; }
        Few.second => { return 1; }
        Few.third => { return 2; }
    }
}

fn byte(v: Byte) effects [] -> u64 {
    match v {
        Byte.zero => { return 0; }
        Byte.other => { return 200; }
    }
}
"""
C = """#include <stddef.h>
#include <setjmp.h>
#include <stdarg.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
typedef enum Few { first, second, third } Few;
typedef uint8_t Byte;
typedef int32_t (*Call)(int32_t);
int32_t twice(int32_t n);
static int32_t three_times(int32_t n) { return n * 3; }
Call thrice(void) { return three_times; }
static inline Call some_call(uint64_t x) { return x < 4 ? 0 : x < 8 ? twice : three_times; }
"""


class Scalar:
    """A type without parts: how it is made from `x`, 64 bits that look random, and added up, on both sides."""

    def __init__(self, name, c, align, op_make, c_make, op_add, c_add):
        self.name, self.c, self.align = name, c, align
        self.tag = "ptr" if name.startswith("Ptr") else name.lower()
        self.op_code = f"""fn make_{self.tag}(n: u64) effects [] -> {name} {{
    let x: u64 = n.wrapping_mul({FACTOR});
    return {op_make};
}}

fn add_{self.tag}(v: &{name}) effects [] -> u64 {{
    return {op_add};
}}
"""
        self.c_code = f"""static inline {c} make_{self.tag}(uint64_t n) {{ uint64_t x = n * {FACTOR}u; return {c_make}; }}
static inline uint64_t add_{self.tag}({c} v) {{ return {c_add}; }}
"""


def scalars():
    out = []
    for bits in (8, 16, 32, 64):
        for sign in ("i", "u"):
            name, c = f"{sign}{bits}", f"{'u' if sign == 'u' else ''}int{bits}_t"
            out.append(Scalar(name, c, bits // 8, f"{name}.truncate(x >> {64 - bits})", f"({c})(x >> {64 - bits})", "u64.truncate(*v)", "(uint64_t)v"))
    for name, c in (("i128", "__int128"), ("u128", "unsigned __int128")):
        out.append(Scalar(
            name, c, 16,
            f"{name}.truncate((u128.from(x) << 64) | u128.from(x ^ 0x5555_5555_5555_5555))",
            f"({c})(((unsigned __int128)x << 64) | (x ^ 0x5555555555555555u))",
            "u64.truncate(*v) ^ u64.truncate(u128.truncate(*v) >> 64).rotate_left(1)",
            "(uint64_t)v ^ ((uint64_t)((unsigned __int128)v >> 64) << 1 | (uint64_t)((unsigned __int128)v >> 127))",
        ))
    for name, c, size in (("f32", "float", 4), ("f64", "double", 8)):
        # A whole number of 20 bits with a sign, which every float can be.
        out.append(Scalar(name, c, size, f"{name}.round_from(x >> 44) - 524288.0", f"({c})(int64_t)(x >> 44) - 524288", "u64.truncate(i64.saturate(*v))", "(uint64_t)(int64_t)v"))
    out.append(Scalar("bool", "_Bool", 1, "(x >> 63) == 1", "(x >> 63) == 1", "u64.from(*v)", "v"))
    out.append(Scalar("Ptr[u8]", "const uint8_t *", 8, "Ptr.from_address(usize.truncate(x >> 20))", "(const uint8_t *)(x >> 20)", "u64.from(v.addr())", "(uint64_t)v"))
    out.append(Scalar("Few", "Few", 4, "some_few(x >> 60)", "(x >> 60) < 5 ? first : (x >> 60) < 9 ? second : third", "few(*v)", "(uint64_t)v"))
    out.append(Scalar("Byte", "Byte", 1, "(x >> 63) == 1 ? Byte.zero : Byte.other", "(x >> 63) ? 0 : 200", "byte(*v)", "v"))
    out.append(Scalar("Call", "Call", 8, "some_call(x >> 60)", "some_call(x >> 60)", "called(*v)", "v ? (uint64_t)v(20) : 3"))
    return out


class Whole:
    """A random type with parts."""

    def __init__(self, r, number, before):
        self.name = self.c = f"T{number}"
        self.tag = self.name.lower()
        self.kind = r.choices(["struct", "union", "packed", "enum"], [70, 12, 9, 9])[0]
        self.before = before
        floats = [t for t in before if t.name == r.choice(["f32", "f64"])] if r.random() < 0.3 else None
        if self.kind == "enum":
            self.groups = [self.parts(r, None, 3) for _ in range(r.choice([2, 2, 3, 4]))]
            r.choice(self.groups).clear()
        else:
            self.groups = [self.parts(r, floats, 7)]
        align = max([t.align for g in self.groups for t, _ in g], default=1)
        self.align = 1 if self.kind == "packed" else max(align, 4) if self.kind == "enum" else align
        self.raised = r.choice([8, 16, 32]) if r.random() < 0.1 else 0
        if self.raised <= self.align:
            self.raised = 0
        self.align = max(self.align, self.raised)
        # Of a union, one part has a value.
        self.used = r.randrange(len(self.groups[0])) if self.kind == "union" else None
        self.op_code, self.c_code = self.in_opoka(), self.in_c()

    def parts(self, r, floats, most):
        """Fields: their types, and the number of elements, or 0 for what is no array."""
        out = []
        for _ in range(min(most, r.choice([1, 1, 2, 2, 2, 3, 3, 4, 5, 7]))):
            wholes = [t for t in self.before if isinstance(t, Whole)]
            t = r.choice(wholes) if wholes and r.random() < 0.25 else r.choice(floats or self.before)
            out.append((t, r.choice([1, 2, 2, 3, 4]) if r.random() < 0.25 else 0))
        return out

    @staticmethod
    def number(i, k):
        return 10 * i + k

    def make(self, t, n, i):
        one = lambda k: f"make_{t.tag}(n.wrapping_mul(31).wrapping_add({self.number(i, k)}))"
        return f"[{', '.join(one(k) for k in range(n))}]" if n else one(0)

    def fields(self):
        return [(i, t, n) for i, (t, n) in enumerate(self.groups[0]) if self.used in (None, i)]

    def in_opoka(self):
        shown = lambda t, n: f"[{t.name}; {n}]" if n else t.name
        step = lambda x: f"    h = h.wrapping_mul(1000003).wrapping_add({x});\n"
        head = f"@align({self.raised})\n" if self.raised else ""
        head += f"@layout({'packed' if self.kind == 'packed' else 'c'})\n@derive(Copy, Clone)\n"
        if self.kind == "enum":
            variants, makes, adds = "", "", ""
            for g, parts in enumerate(self.groups):
                payload = ", ".join(shown(t, n) for t, n in parts)
                variants += f"    v{g}{f'({payload})' if parts else ''},\n"
                values = ", ".join(self.make(t, n, i) for i, (t, n) in enumerate(parts))
                makes += f"        {g if g + 1 < len(self.groups) else '_'} => {{ return {self.name}.v{g}{f'({values})' if parts else ''}; }}\n"
                body = "".join(step(f"add_{t.tag}(&p{i}[{k}])") if n else step(f"add_{t.tag}(p{i})") for i, (t, n) in enumerate(parts) for k in range(n or 1))
                names = ", ".join(f"p{i}" for i in range(len(parts)))
                adds += f"        {self.name}.v{g}{f'({names})' if parts else ''} => {{\n    h = {g};\n{body}        }}\n"
            return f"""{head}pub enum {self.name} {{
{variants}}}

fn make_{self.tag}(n: u64) effects [] -> {self.name} {{
    match n % {len(self.groups)} {{
{makes}    }}
}}

fn add_{self.tag}(v: &{self.name}) effects [] -> u64 {{
    var h: u64 = 7;
    match v {{
{adds}    }}
    return h;
}}
"""
        fields = "".join(f"    f{i}: {shown(t, n)},\n" for i, (t, n) in enumerate(self.groups[0]))
        made = ", ".join(f"f{i}: {self.make(t, n, i)}" for i, t, n in self.fields())
        body = ""
        for i, t, n in self.fields():
            if self.kind == "packed":
                # A field that is not aligned cannot be borrowed.
                body += f"    let p{i}: {shown(t, n)} = v.f{i};\n"
                body += "".join(step(f"add_{t.tag}(&p{i}[{k}])") for k in range(n)) if n else step(f"add_{t.tag}(&p{i})")
            elif n:
                body += f"    let p{i}: &[{t.name}; {n}] = &v.f{i};\n" + "".join(step(f"add_{t.tag}(&p{i}[{k}])") for k in range(n))
            else:
                body += step(f"add_{t.tag}(&v.f{i})")
        if self.kind == "union":
            body = f'    unsafe("this part has the value") {{\n{body}    }}\n'
        return f"""{head}pub {'union' if self.kind == 'union' else 'struct'} {self.name} {{
{fields}}}

fn make_{self.tag}(n: u64) effects [] -> {self.name} {{
    return {self.name}({made});
}}

fn add_{self.tag}(v: &{self.name}) effects [] -> u64 {{
    var h: u64 = 7;
{body}    return h;
}}
"""

    def in_c(self):
        def parts(group, prefix, at):
            fields = " ".join(f"{t.c} {prefix}{i}{f'[{n}]' if n else ''};" for i, (t, n) in enumerate(group))
            made, added = "", ""
            for i, (t, n) in enumerate(group):
                if self.used not in (None, i):
                    continue
                for k in range(n or 1):
                    place = f"{at}{prefix}{i}{f'[{k}]' if n else ''}"
                    value = f"make_{t.tag}(n * 31 + {self.number(i, k)})"
                    # GCC 13 lets a function write its result into a packed struct as if it were aligned there.
                    made += f" {{ {t.c} x = {value}; {place} = x; }}" if self.kind == "packed" else f" {place} = {value};"
                    added += f" h = h * 1000003 + add_{t.tag}({place});"
            return fields, made, added

        attributes = [f"aligned({self.raised})"] if self.raised else []
        attributes += ["packed"] if self.kind == "packed" else []
        words = f"__attribute__(({', '.join(attributes)})) " if attributes else ""
        if self.kind == "enum":
            all_parts = [parts(g, "p", f"v.u.v{i}.") for i, g in enumerate(self.groups)]
            union = " ".join(f"struct {{ {x[0]} }} v{i};" for i, x in enumerate(all_parts) if x[0])
            fields = f"int32_t tag; {f'union {{ {union} }} u;' if union else ''}"
            made = f" v.tag = n % {len(self.groups)}; switch (v.tag) {{" + "".join(f" case {i}:{x[1]} break;" for i, x in enumerate(all_parts)) + " }"
            added = " h = v.tag; switch (v.tag) {" + "".join(f" case {i}:{x[2]} break;" for i, x in enumerate(all_parts)) + " }"
        else:
            fields, made, added = parts(self.groups[0], "f", "v.")
        kind = "union" if self.kind == "union" else "struct"
        return f"""typedef {kind} {words}{self.name} {{ {fields} }} {self.name};
static inline {self.name} make_{self.tag}(uint64_t n) {{ {self.name} v; __builtin_memset(&v, 0xee, sizeof v);{made} return v; }}
static inline uint64_t add_{self.tag}({self.name} v) {{ uint64_t h = 7;{added} return h; }}
"""


def program(r, count, most):
    """The two files. No parameter is aligned to more than `most` bytes."""
    types = scalars()
    for i in range(max(6, count // 3)):
        types.append(Whole(r, i, list(types)))
    wholes = [t for t in types if isinstance(t, Whole)]
    ax, c = [Opoka] + [t.op_code for t in types], [C] + [t.c_code for t in types]
    foreign, tries, callees, callers, jury = [], [], [], [], []

    for t in wholes:
        # The size and the alignment, and values that the other side has written.
        foreign.append(f"    fn layout_{t.tag}() effects [] -> u64;\n    fn through_{t.tag}(p: Ptr[{t.name}], q: PtrMut[{t.name}], n: u64) effects [io] -> u64;\n")
        callees.append(f"uint64_t layout_{t.tag}(void) {{ return sizeof({t.c}) * 256 | _Alignof({t.c}); }}\n"
                       f"uint64_t through_{t.tag}(const {t.c} *p, {t.c} *q, uint64_t n) {{ *q = make_{t.tag}(n); return add_{t.tag}(*p); }}")
        ax.append(f"""fn look_{t.tag}(n: u64) effects [io] -> bool {{
    let mine: {t.name} = make_{t.tag}(n);
    var other: {t.name} = make_{t.tag}(n.wrapping_add(1));
    unsafe("both pointers lead to a value for the whole call") {{
        let sum: u64 = through_{t.tag}(Ptr.from(&mine), PtrMut.from(&mut other), n.wrapping_add(2));
        let want: u64 = u64.from(core.mem.size_of[{t.name}]()).wrapping_mul(256) | u64.from(core.mem.align_of[{t.name}]());
        return layout_{t.tag}() == want and sum == add_{t.tag}(&mine) and add_{t.tag}(&other) == add_{t.tag}(&make_{t.tag}(n.wrapping_add(2)));
    }}
}}
""")
        tries.append(f"    if not look_{t.tag}({r.randrange(1 << 40)}) {{\n        io.println(f\"wrong: layout of {t.name}\");\n    }}\n")

    pick = lambda list_: r.choice([t for t in list_ if isinstance(t, Whole)]) if r.random() < 0.6 else r.choice(list_)
    fit = [t for t in types if t.align <= most]
    for k in range(count):
        params, ret = [pick(fit) for _ in range(r.choice([0, 1, 2, 3, 4, 5, 6, 8, 11]))], pick(types)
        numbered = list(enumerate(params))
        n = r.randrange(1 << 40)

        # The functions that are called. What they give back depends on all that they get.
        c_params = ", ".join(f"{t.c} p{i}" for i, t in numbered) or "void"
        seen = "".join(f" h = h * 1000003 + add_{t.tag}(p{i});" for i, t in numbered)
        seen += "".join(f' __builtin_memset(&p{i}, 0x5a, sizeof p{i}); __asm__("" : : "r"(&p{i}) : "memory");' for i, _ in numbered)
        callees.append(f"{ret.c} NAME({k})({c_params}) {{ uint64_t h = {k};{seen} return make_{ret.tag}(h); }}\nvoid *pointer_{k}(void) {{ return (void *)NAME({k}); }}")
        op_params = ", ".join(f"p{i}: {t.name}" for i, t in numbered)
        pointer = f"extern \"c\" fn({', '.join(t.name for t in params)}) effects [] -> {ret.name}"
        foreign.append(f"    fn c_{k}({op_params}) effects [] -> {ret.name};\n    fn call_{k}(n: u64) effects [io] -> u64;\n    fn pointer_{k}() effects [] -> {pointer};\n")
        step = lambda h, x: f"    {h} = {h}.wrapping_mul(1000003).wrapping_add({x});\n"
        ax.append(f"@export(\"a_{k}\")\npub extern \"c\" fn a_{k}({op_params}) effects [] -> {ret.name} {{\n    var h: u64 = {k};\n"
                  + "".join(step("h", f"add_{t.tag}(&p{i})") for i, t in numbered) + f"    return make_{ret.tag}(h);\n}}\n")

        # Who calls them, and what is expected.
        args = ", ".join(f"make_{t.tag}(n + {i})" for i, t in numbered)
        sent = "".join(f" h = h * 1000003 + add_{t.tag}(make_{t.tag}(n + {i}));" for i, t in numbered)
        callers.append(f"{ret.c} a_{k}({c_params});\nuint64_t call_{k}(uint64_t n) {{ uint64_t h = {k};{sent} return add_{ret.tag}(a_{k}({args})) - add_{ret.tag}(make_{ret.tag}(h)); }}")
        args = ", ".join(f"v{i}" for i, _ in numbered)
        ax.append(f"""fn try_{k}(n: u64) effects [io] -> bool {{
{''.join(f'    let v{i}: {t.name} = make_{t.tag}(n.wrapping_add({i}));{chr(10)}' for i, t in numbered)}    var h: u64 = {k};
{''.join(step('h', f'add_{t.tag}(&v{i})') for i, t in numbered)}    unsafe("the declarations agree") {{
        let there: {ret.name} = c_{k}({args});
        let here: {ret.name} = a_{k}({args});
        let back: u64 = call_{k}(n);
        let f: {pointer} = n % 2 == 0 ? a_{k} : pointer_{k}();
        let again: {ret.name} = f({args});
        let want: u64 = add_{ret.tag}(&make_{ret.tag}(h));
        var k: u64 = {k};
{''.join(step('k', f'add_{t.tag}(&v{i})') for i, t in numbered)}        return add_{ret.tag}(&there) == want and add_{ret.tag}(&here) == want and back == 0 and add_{ret.tag}(&again) == want and k == h;
    }}
}}
""")
        shown = f"({', '.join(t.name for t in params)}) -> {ret.name}"
        tries.append(f"    if tried({k}) and not try_{k}({n}) {{\n        io.println(f\"wrong: {k} {shown}\");\n    }}\n")
        jury.append(f"    if (sigsetjmp(back, 1) || call_{k}({n})) printf(\"{k} \");")

    # Variadic functions: in C a small number would be made larger behind `...`, and Opoka refuses to do that.
    kept = [t for t in fit if t.name not in ("i8", "u8", "i16", "u16", "f32", "bool", "Byte")]
    for k in range(count, count + count // 4):
        params, ret = [pick(fit) for _ in range(r.choice([0, 1, 2, 5]))] + [pick(kept)], pick(types)
        named = len(params)
        params += [pick(kept) for _ in range(r.choice([0, 1, 2, 3, 5, 9, 14]))]
        numbered = list(enumerate(params))
        n = r.randrange(1 << 40)
        declared = ", ".join(f"{t.c} p{i}" for i, t in numbered[:named]) + ", ..."
        seen = "".join(f" h = h * 1000003 + add_{t.tag}(p{i});" for i, t in numbered[:named])
        seen += "".join(f" {{ {t.c} x = va_arg(l, {t.c}); h = h * 1000003 + add_{t.tag}(x); }}" for t in params[named:])
        callees.append(f"{ret.c} w_{k}({declared}) {{ va_list l; va_start(l, p{named - 1}); uint64_t h = {k};{seen} va_end(l); return make_{ret.tag}(h); }}")
        args = ", ".join(f"make_{t.tag}(n + {i})" for i, t in numbered)
        sent = "".join(f" h = h * 1000003 + add_{t.tag}(make_{t.tag}(n + {i}));" for i, t in numbered)
        callers.append(f"{ret.c} w_{k}({declared});\nuint64_t call_{k}(uint64_t n) {{ uint64_t h = {k};{sent} return add_{ret.tag}(w_{k}({args})) - add_{ret.tag}(make_{ret.tag}(h)); }}")
        jury.append(f"    if (sigsetjmp(back, 1) || call_{k}({n})) printf(\"{k} \");")
        foreign.append(f"    fn w_{k}({', '.join(f'p{i}: {t.name}' for i, t in numbered[:named])}, ...) effects [] -> {ret.name};\n")
        ax.append(f"""fn try_{k}(n: u64) effects [io] -> bool {{
{''.join(f'    let v{i}: {t.name} = make_{t.tag}(n.wrapping_add({i}));{chr(10)}' for i, t in numbered)}    var h: u64 = {k};
{''.join(step('h', f'add_{t.tag}(&v{i})') for i, t in numbered)}    unsafe("the function reads what it gets here") {{
        let there: {ret.name} = w_{k}({', '.join(f'v{i}' for i, _ in numbered)});
        return add_{ret.tag}(&there) == add_{ret.tag}(&make_{ret.tag}(h));
    }}
}}
""")
        shown = f"({', '.join(t.name for t in params[:named])}, ... {', '.join(t.name for t in params[named:])}) -> {ret.name}"
        tries.append(f"    if tried({k}) and not try_{k}({n}) {{\n        io.println(f\"wrong: {k} {shown}\");\n    }}\n")

    ax.append("extern \"c\" {\n" + "\n".join(foreign) + "}\n")
    ax.append("@export(\"compare\")\npub extern \"c\" fn compare() effects [io] {\n" + "".join(tries) + "    io.println(f\"done\");\n}\n")
    # The same functions, once called by Opoka and once by another compiler of C.
    c += ["#ifdef JURY\n#define NAME(k) a_##k\n#else\n#define NAME(k) c_##k\n#endif\n#ifndef CALLERS", *callees, "#endif\n#ifndef CALLEES", *callers]
    c.append("#ifdef JURY\nint32_t twice(int32_t n) { return n * 2; }\n"
             "static sigjmp_buf back;\nstatic void caught(int s) { siglongjmp(back, 1); }\n"
             "int main(void) {\n    signal(SIGSEGV, caught); signal(SIGBUS, caught); signal(SIGILL, caught);\n" + "\n".join(jury) + "\n    return 0;\n}\n"
             "#else\nvoid compare(void);\nstatic _Bool odd[100000];\n_Bool left_out(uint32_t k) { return odd[k]; }\n"
             "int main(int n, char **given) { while (--n) odd[atoi(given[n])] = 1; compare(); return 0; }\n#endif\n#endif")
    return "\n".join(ax), "\n".join(c) + "\n"


def disagree(first, second, path, runner):
    """The numbers of the signatures that two compilers of C do not see in the same way."""
    out = set()
    for callee, caller in ((first, second), (second, first)):
        for cc, part in ((callee, "CALLEES"), (caller, "CALLERS")):
            # `thrice` belongs to the callees.
            hidden = [] if part == "CALLEES" else ["-Dthrice=thrice_"]
            subprocess.run([*cc, "-w", "-Wno-psabi", "-c", "-DJURY", f"-D{part}", *hidden, "-o", path(part), path("abi.c")], check=True)
        subprocess.run([*first, "-o", path("jury"), path("CALLEES"), path("CALLERS")], check=True)
        done = run([*runner, path("jury")])
        if done.returncode != 0:
            sys.exit(f"the compilers of C cannot be compared: status {done.returncode}")
        out |= set(done.stdout.split())
    return sorted(out)


def run(command, **more):
    return subprocess.run(command, capture_output=True, text=True, **more)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--opc", required=True)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--rounds", type=int, default=3)
    p.add_argument("--count", type=int, default=100)
    p.add_argument("--target")
    p.add_argument("--keep", help="a directory for the files of the last round")
    a = p.parse_args()
    opc = os.path.abspath(a.opc)
    target = ["--target", a.target] if a.target else []
    compilers, runner = [["gcc", "-O2"], ["clang", "-O1"]], []
    arm = (a.target or os.uname().machine).startswith("aarch64")
    if arm and os.uname().machine != "aarch64":
        compilers = [["aarch64-linux-gnu-gcc", "-O2"], ["clang", "--target=aarch64-linux-gnu", "-O1"]]
        runner = ["qemu-aarch64", "-L", "/usr/aarch64-linux-gnu"]
    ways = [[], ["--release", "--backend", "cranelift"]] + ([["--release", "--backend", "llvm"]] if shutil.which("clang") else [])
    compilers = [c for c in compilers if shutil.which(c[0])]
    if not compilers:
        sys.exit("this needs GCC or Clang")
    types = signatures = wrong = odd = 0
    with tempfile.TemporaryDirectory() as temporary:
        directory = a.keep or temporary
        os.makedirs(directory, exist_ok=True)
        path = lambda name: os.path.join(directory, name)
        for round_ in range(a.rounds):
            ax, c = program(random.Random(a.seed * 1000003 + round_), a.count, 32 if arm else 16)
            open(path("abi.op"), "w").write(ax)
            open(path("abi.c"), "w").write(c)
            unsure = disagree(*compilers, path, runner) if len(compilers) == 2 else []
            odd += len(unsure)
            types += max(6, a.count // 3)
            signatures += a.count + a.count // 4
            for way in ways:
                done = run([opc, "build", *target, *way, "--object", "-o", path("ax.o"), path("abi.op")], env={**os.environ, "OPC_CACHE": "off"})
                if done.returncode != 0:
                    sys.exit(f"seed {a.seed} round {round_} {way}: opc says\n{(done.stdout + done.stderr)[:3000]}")
                for cc in compilers:
                    done = run([*cc, "-w", "-Wno-psabi", "-o", path("program"), path("abi.c"), path("ax.o"), "-lm"])
                    if done.returncode != 0:
                        sys.exit(f"seed {a.seed} round {round_} {way} {cc[0]}: {done.stderr[:3000]}")
                    done = run([*runner, path("program"), *(unsure if cc is compilers[-1] else [])])
                    lines = done.stdout.split("\n")
                    bad = [l for l in lines if l.startswith("wrong")]
                    bad += [f"it ended with status {done.returncode}"] if done.returncode != 0 or "done" not in lines else []
                    wrong += len(bad)
                    if bad:
                        print(f"seed {a.seed} round {round_}, {' '.join(way) or 'as it is'}, {cc[0]}:")
                        print("\n".join(bad[:8]), flush=True)
    print(f"types: {types}, signatures: {signatures}, each in {len(ways)} ways with {len(compilers)} compilers of C, wrong: {wrong}; the compilers of C differ about {odd}")
    sys.exit(wrong != 0)


if __name__ == "__main__":
    main()
