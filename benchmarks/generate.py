"""Writes the same large program in every language, to measure compilers with.

It has files with 100 functions each, and one that calls them. A function goes over a slice with a loop and a branch, puts its
results in a struct, and calls the function before it. Ten of them make a chain, which ends in a function of the first file.
All that differs between them are numbers. The lengths of the slices are not known to a compiler, so it cannot find out that
the calls soon end and leave out most of the program.
"""
import os
import sys

EACH = 100
CHAIN = 10


def numbers(i):
    """The constants of function `i`."""
    x = (i * 2654435761 + 12345) & 0xffffffff
    return x | 1, 1 << (x % 5), x % 13 + 1, (x >> 7) % 1000003 + 1


Opoka = """
pub fn g{i}(v: Span[u32], x: u32) -> u32 {{
    var sum: u32 = x.wrapping_mul({k});
    for e in v {{
        if (*e & {c}) == 0 {{
            sum = sum.wrapping_add(*e);
        }} else {{
            sum ^= *e >> {s};
        }}
    }}
    let p: Pair = Pair(a: sum % {t}, b: u64.from(x) * 77);
    if p.a % 3 == 0 and v.len() > 1 {{
        return {before}(v[1..v.len()], p.a);
    }}
    return p.a ^ u32.truncate(p.b >> 7);
}}
"""
RUST = """
pub fn g{i}(v: &[u32], x: u32) -> u32 {{
    let mut sum = x.wrapping_mul({k});
    for e in v {{
        if (*e & {c}) == 0 {{
            sum = sum.wrapping_add(*e);
        }} else {{
            sum ^= *e >> {s};
        }}
    }}
    let p = Pair {{ a: sum % {t}, b: x as u64 * 77 }};
    if p.a % 3 == 0 && v.len() > 1 {{
        return {before}(&v[1..], p.a);
    }}
    p.a ^ (p.b >> 7) as u32
}}
"""
ZIG = """
pub fn g{i}(v: []const u32, x: u32) u32 {{
    var sum: u32 = x *% {k};
    for (v) |e| {{
        if ((e & {c}) == 0) {{
            sum +%= e;
        }} else {{
            sum ^= e >> {s};
        }}
    }}
    const p: Pair = .{{ .a = sum % {t}, .b = @as(u64, x) * 77 }};
    if (p.a % 3 == 0 and v.len > 1) {{
        return {before}(v[1..], p.a);
    }}
    return p.a ^ @as(u32, @truncate(p.b >> 7));
}}
"""
C = """
uint32_t g{i}(const uint32_t *v, size_t n, uint32_t x) {{
    uint32_t sum = x * {k}u;
    for (size_t j = 0; j < n; j++) {{
        if ((v[j] & {c}) == 0) {{
            sum += v[j];
        }} else {{
            sum ^= v[j] >> {s};
        }}
    }}
    struct Pair p = {{sum % {t}, (uint64_t)x * 77}};
    if (p.a % 3 == 0 && n > 1) {{
        return {before}(v + 1, n - 1, p.a);
    }}
    return p.a ^ (uint32_t)(p.b >> 7);
}}
"""
CPP = """
uint32_t g{i}(std::span<const uint32_t> v, uint32_t x) {{
    uint32_t sum = x * {k}u;
    for (uint32_t e : v) {{
        if ((e & {c}) == 0) {{
            sum += e;
        }} else {{
            sum ^= e >> {s};
        }}
    }}
    Pair p = {{sum % {t}, uint64_t(x) * 77}};
    if (p.a % 3 == 0 && v.size() > 1) {{
        return {before}(v.subspan(1), p.a);
    }}
    return p.a ^ uint32_t(p.b >> 7);
}}
"""


RUN = {
    "opoka": """
/// Calls all of this part.
pub fn run{m}(v: Span[u32], x: u32) -> u32 {{
    var sum: u32 = 0;
{calls}    return sum;
}}
""",
    "rust": """
pub fn run{m}(v: &[u32], x: u32) -> u32 {{
    let mut sum = 0;
{calls}    sum
}}
""",
    "zig": """
pub fn run{m}(v: []const u32, x: u32) u32 {{
    var sum: u32 = 0;
{calls}    return sum;
}}
""",
    "c": """
uint32_t run{m}(const uint32_t *v, size_t n, uint32_t x) {{
    uint32_t sum = 0;
{calls}    return sum;
}}
""",
    "c++": """
uint32_t run{m}(std::span<const uint32_t> v, uint32_t x) {{
    uint32_t sum = 0;
{calls}    return sum;
}}
""",
}


def functions(language, m, changed):
    text = {"opoka": Opoka, "rust": RUST, "zig": ZIG, "c": C, "c++": CPP}[language]
    first = "m0.first" if language == "zig" and m else "first"
    out = []
    for i in range(m * EACH, (m + 1) * EACH):
        k, c, s, t = numbers(i)
        if i == changed:
            k ^= 0x5550
        out.append(text.format(i=i, k=k, c=c, s=s, t=t, before=first if i % CHAIN == 0 else f"g{i - 1}"))
    ends = range(m * EACH + CHAIN - 1, (m + 1) * EACH, CHAIN)
    out.append(RUN[language].format(m=m, calls="".join(f"    sum ^= g{i}({'v, n, x' if language == 'c' else 'v, x'});\n" for i in ends)))
    return "".join(out)


def module(language, m, changed=None):
    body = functions(language, m, changed)
    if language == "opoka":
        head = f"//! Part {m}.\n\n" + ("use m0.Pair;\nuse m0.first;\n" if m else "pub struct Pair {\n    pub a: u32,\n    pub b: u64,\n}\n\npub fn first(v: Span[u32], x: u32) -> u32 {\n    return x ^ v[0];\n}\n")
    elif language == "rust":
        head = "use crate::m0::{Pair, first};\n" if m else "pub struct Pair {\n    pub a: u32,\n    pub b: u64,\n}\n\npub fn first(v: &[u32], x: u32) -> u32 {\n    x ^ v[0]\n}\n"
    elif language == "zig":
        head = "const m0 = @import(\"m0.zig\");\nconst Pair = m0.Pair;\n" if m else "pub const Pair = struct {\n    a: u32,\n    b: u64,\n};\n\npub fn first(v: []const u32, x: u32) u32 {\n    return x ^ v[0];\n}\n"
    else:
        view = "const uint32_t *v, size_t n" if language == "c" else "std::span<const uint32_t> v"
        head = '#include "pair.h"\n' + ("" if m else f"\nuint32_t first({view}, uint32_t x) {{\n    return x ^ v[0];\n}}\n")
    return head + body


def main_file(language, modules):
    calls = lambda form: "".join(form.format(m=m) for m in range(modules))
    values = "1, 22, 333, 4444, 55555, 666666, 7777777, 88888888"
    if language == "opoka":
        uses = "".join(sorted(f"use m{m}.run{m};\n" for m in range(modules)))
        return f"//! Calls everything.\n\n{uses}use std.io;\n\nfn main() effects [io, trap] {{\n    let v: [u32; 8] = [{values}];\n    var sum: u32 = 0;\n    for x in 0_u32..20 {{\n{calls('        sum ^= run{m}(v[0..usize.from(x % 5) + 4], x);' + chr(10))}    }}\n    io.println(f\"{{sum}}\");\n}}\n"
    if language == "rust":
        mods = "".join(f"mod m{m};\n" for m in range(modules))
        return f"#![allow(dead_code)]\n{mods}\nfn main() {{\n    let v = [{values}];\n    let mut sum = 0;\n    for x in 0..20 {{\n{calls('        sum ^= m{m}::run{m}(&v[..x as usize % 5 + 4], x);' + chr(10))}    }}\n    println!(\"{{sum}}\");\n}}\n"
    if language == "zig":
        # Zig looks only at what is used, and the others compile everything.
        mods = "".join(f"const m{m} = @import(\"m{m}.zig\");\n" for m in range(modules))
        return f"const std = @import(\"std\");\n{mods}\npub fn main(init: std.process.Init) !void {{\n    const v = [_]u32{{ {values} }};\n    var sum: u32 = 0;\n    var x: u32 = 0;\n    while (x < 20) : (x += 1) {{\n{calls('        sum ^= m{m}.run{m}(v[0 .. x % 5 + 4], x);' + chr(10))}    }}\n    var buffer: [64]u8 = undefined;\n    var w: std.Io.File.Writer = .initStreaming(.stdout(), init.io, &buffer);\n    try w.interface.print(\"{{}}\\n\", .{{sum}});\n    try w.interface.flush();\n}}\n"
    if language == "c":
        return "#include <stdio.h>\n#include \"pair.h\"\n" + calls("uint32_t run{m}(const uint32_t *v, size_t n, uint32_t x);\n") + f"\nint main(void) {{\n    uint32_t v[] = {{{values}}}, sum = 0;\n    for (uint32_t x = 0; x < 20; x++) {{\n{calls('        sum ^= run{m}(v, x % 5 + 4, x);' + chr(10))}    }}\n    printf(\"%u\\n\", sum);\n}}\n"
    return "#include <iostream>\n#include \"pair.h\"\n" + calls("uint32_t run{m}(std::span<const uint32_t> v, uint32_t x);\n") + f"\nint main() {{\n    uint32_t v[] = {{{values}}}, sum = 0;\n    for (uint32_t x = 0; x < 20; x++) {{\n{calls('        sum ^= run{m}(std::span(v, x % 5 + 4), x);' + chr(10))}    }}\n    std::cout << sum << '\\n';\n}}\n"


SUFFIX = {"opoka": "op", "rust": "rs", "zig": "zig", "c": "c", "c++": "cpp"}


def write(directory, language, modules, changed=None):
    os.makedirs(directory, exist_ok=True)
    suffix = SUFFIX[language]
    for m in range(modules):
        put(os.path.join(directory, f"m{m}.{suffix}"), module(language, m, changed))
    put(os.path.join(directory, f"main.{suffix}"), main_file(language, modules))
    if language in ("c", "c++"):
        lines = ["#include <stddef.h>", "#include <stdint.h>", "struct Pair {", "    uint32_t a;", "    uint64_t b;", "};", "uint32_t first(%s, uint32_t x);" % ("const uint32_t *v, size_t n" if language == "c" else "std::span<const uint32_t> v")]
        put(os.path.join(directory, "pair.h"), "\n".join((["#include <span>"] if language == "c++" else []) + lines) + "\n")
        parts = " ".join(f"m{m}.o" for m in range(modules)) + " main.o"
        rule = "%.o: %.c pair.h\n\t$(CC) $(FLAGS) -c -o $@ $<\n" if language == "c" else "%.o: %.cpp pair.h\n\t$(CC) $(FLAGS) -std=c++20 -c -o $@ $<\n"
        put(os.path.join(directory, "Makefile"), f"main: {parts}\n\t$(CC) $(FLAGS) -o $@ $^\n{rule}")


def put(path, text):
    """Leaves a file alone that is as it should be, for tools that look at its time."""
    if not os.path.exists(path) or open(path).read() != text:
        with open(path, "w") as f:
            f.write(text)


if __name__ == "__main__":
    write(sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4]) if len(sys.argv) > 4 else None)
