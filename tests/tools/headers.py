#!/usr/bin/env python3
"""Compares the declarations that `opc bind` makes of random headers with what C does with the same headers.

Each round makes a header with random structs and unions: with bit-fields, attributes, `#pragma pack`, parts that have
no name, arrays, pointers and enums, and with macros. `opc bind` turns it into a module of Opoka. For each type, C
writes a value into every field and Opoka reads it, then Opoka writes one into every field and C reads it, and both
give values to each other as parameters and results. The two also compare sizes, alignments, constants and enums.

Then the way back: a module exports functions with the same types, `opc header` makes a header of it, and a program in C
uses that header together with the functions of the first one.

A field is found again by the number at the end of its name, wherever the binder has put it.

GCC and Clang do not agree about everything: only GCC lets bit-fields without a name count when it decides where a
value travels. Both are compared with each other first, and what they do differently is only tried with GCC.

    python3 tests/tools/headers.py --opc compiler/target/release/opc --seed 1 --rounds 5 --count 40
    python3 tests/tools/headers.py --opc ... --target aarch64-linux
"""

import argparse
import os
import random
import re
import shutil
import subprocess
import sys
import tempfile

# Numbers: how C calls the type, its bits, and whether it has a sign. The sign of `char` depends on the machine.
NUMBERS = [
    ("char", 7, False), ("signed char", 8, True), ("unsigned char", 8, False), ("short", 16, True), ("unsigned short int", 16, False), ("int", 32, True),
    ("unsigned", 32, False), ("long", 64, True), ("unsigned long", 64, False), ("long long", 64, True), ("unsigned long long int", 64, False),
    ("int8_t", 8, True), ("uint8_t", 8, False), ("int16_t", 16, True), ("uint16_t", 16, False), ("int32_t", 32, True), ("uint32_t", 32, False),
    ("int64_t", 64, True), ("uint64_t", 64, False), ("size_t", 64, False), ("ptrdiff_t", 64, True), ("uintptr_t", 64, False), ("wchar_t", 31, False),
    ("__int128", 128, True), ("unsigned __int128", 128, False), ("word", 32, False), ("Offset", 64, True),
]
FIELDS = [n for n in NUMBERS if n[1] <= 64 and n[0] != "wchar_t"]
POINTERS = ["void *", "const char *", "struct opaque *", "const int *", "callback ", "unsigned char **", "const void *const "]
HEAD = """#pragma once
#include <stddef.h>
#include <stdint.h>
typedef unsigned int word;
typedef long Offset;
typedef int (*callback)(void *, int);
struct opaque;
enum plain { PLAIN_ZERO, PLAIN_ONE, PLAIN_SEVEN = 7 };
typedef enum { SIGNED_LOW = -2, SIGNED_NONE = 0, SIGNED_HIGH = 5 } Signed;
"""


class Leaf:
    """Something in a type that has a value of its own: the way to it, as names and indices, and two values for it."""

    def __init__(self, way, kind, bits, signed, r):
        self.way, self.kind = way, kind
        values = []
        for _ in range(2):
            if kind == "bool":
                values.append(r.randrange(2))
            elif kind == "float":
                values.append(r.randrange(-4000, 4000) / 8)
            elif kind == "enum":
                values.append(r.choice([0, 1, 7][:3 if bits >= 3 else 2]))
            elif kind == "signed enum":
                values.append(r.choice([-2, 0, 1 if bits < 4 else 5]))
            elif kind == "pointer":
                values.append(r.choice([0, r.randrange(1, 1 << 47)]))
            else:
                low, high = (-(1 << (bits - 1)), 1 << (bits - 1)) if signed else (0, 1 << bits)
                values.append(r.choice([low, high - 1, r.randrange(low, high), r.randrange(low, high)]))
        self.values = values

    def under(self, step):
        out = object.__new__(Leaf)
        out.way, out.kind, out.values = [step, *self.way], self.kind, self.values
        return out


class Type:
    def __init__(self, name, written, c, leaves, by_value):
        self.name, self.written, self.c, self.leaves, self.by_value = name, written, c, leaves, by_value


class Maker:
    def __init__(self, r):
        self.r, self.next, self.types = r, 0, []

    def name(self):
        """A name in one of the styles that headers have."""
        self.next += 1
        return self.r.choice(["f", "fooBar", "Some_", "ALL_CAPS", "xY", "_low", "a_b", "HTTPPort"]) + str(self.next)

    def body(self, union, depth, bits=True):
        """The fields of a struct or a union: their text, and the leaves that can have values at the same time."""
        r = self.r
        fields, leaves = [], []
        for _ in range(r.randint(1, 5 if depth == 0 else 3)):
            text, own = self.field(depth, bits)
            fields.append(text)
            leaves.append(own)
        if union:
            chosen = [l for l in leaves if l] or [[]]
            return fields, r.choice(chosen)
        return fields, [l for own in leaves for l in own]

    def field(self, depth, bits):
        r = self.r
        name = self.name()
        roll = r.random()
        if roll < 0.28 and bits:
            return self.bit_field(name)
        if roll < 0.62:
            c, width, signed = r.choice(NUMBERS)
            return self.maybe_array(c + " ", name, lambda: Leaf([], "number", width, signed, r))
        if roll < 0.68:
            return self.maybe_array(r.choice(["float ", "double "]), name, lambda: Leaf([], "float", 0, True, r))
        if roll < 0.72:
            return self.maybe_array("_Bool ", name, lambda: Leaf([], "bool", 1, False, r))
        if roll < 0.76:
            c, kind = r.choice([("enum plain ", "enum"), ("Signed ", "signed enum")])
            return self.maybe_array(c, name, lambda: Leaf([], kind, 32, True, r))
        if roll < 0.84:
            return self.maybe_array(r.choice(POINTERS), name, lambda: Leaf([], "pointer", 64, False, r))
        if roll < 0.9 and self.types:
            t = r.choice(self.types)
            if r.random() < 0.3:
                n = r.randint(1, 3)
                return f"{t.c} {name}[{n}];", [l.under((name, i)) for i in range(n) for l in t.leaves]
            return f"{t.c} {name};", [l.under((name, None)) for l in t.leaves]
        if depth < 2:
            union = r.random() < 0.45
            fields, leaves = self.body(union, depth + 1, bits)
            word = "union" if union else "struct"
            inside = f"{word} {{ {' '.join(fields)} }}"
            if r.random() < 0.5:
                # Its fields count as fields of what is around it.
                return f"{inside};", leaves
            return f"{inside} {name};", [l.under((name, None)) for l in leaves]
        return f"int {name};", [Leaf([(name, None)], "number", 32, True, r)]

    def maybe_array(self, c, name, leaf):
        r = self.r
        shape = r.choice([[], [], [], [], [r.randint(1, 5)], [r.randint(1, 3), r.randint(1, 3)]])
        marks = "".join(f"[{n}]" for n in shape)
        if c.startswith("const void *const"):
            marks = ""
        if not marks:
            aligned = f" __attribute__((aligned({r.choice([2, 4, 8, 16])})))" if r.random() < 0.05 else ""
            l = leaf()
            l.way = [(name, None)]
            # A pointer that is constant can only be set where the whole is made.
            text = c.replace("*const ", "*")
            return f"{text}{name}{aligned};", [l]
        out = []
        for i in range(shape[0]):
            for j in range(shape[1]) if len(shape) > 1 else [None]:
                l = leaf()
                l.way = [(name, (i, j) if j is not None else i)]
                out.append(l)
        return f"{c}{name}{marks};", out

    def bit_field(self, name):
        r = self.r
        roll = r.random()
        if roll < 0.1:
            return f"int : {r.choice([0, 0, 3, 9])};", []
        if roll < 0.2:
            return f"_Bool {name} : 1;", [Leaf([(name, None)], "bool", 1, False, r)]
        if roll < 0.3:
            width = r.randint(3, 8)
            return f"enum plain {name} : {width};", [Leaf([(name, None)], "enum", width, False, r)]
        c, bits, signed = r.choice(FIELDS)
        width = r.randint(1, 8 if c == "char" else bits)
        if c == "char":
            # Whether such a number has a sign depends on the machine, so only small ones are used.
            return f"char {name} : {width};", [Leaf([(name, None)], "number", width - 1, False, r)] if width > 1 else []
        return f"{c} {name} : {width};", [Leaf([(name, None)], "number", width, signed, r)]

    def type(self):
        r = self.r
        k = len(self.types)
        union = r.random() < 0.15
        fields, leaves = self.body(union, 0)
        word = "union" if union else "struct"
        tail = r.random() < 0.05 and not union
        if tail:
            fields.append(f"{r.choice(['char', 'int', 'double'])} {self.name()}[];")
        roll = r.random()
        marks = ""
        if roll < 0.12:
            marks = " __attribute__((packed))"
        elif roll < 0.2:
            marks = f" __attribute__((aligned({r.choice([1, 2, 4, 8, 16, 32, 64])})))"
        elif roll < 0.24:
            marks = f" __attribute__((packed, aligned({r.choice([2, 4, 8])})))"
        inside = "{\n    " + "\n    ".join(fields) + "\n}"
        style = r.randrange(3)
        if style == 0:
            c, text = f"{word} S{k}", f"{word} S{k} {inside}{marks};"
        elif style == 1:
            c, text = f"S{k}", f"typedef {word} {inside}{marks} S{k};"
        else:
            c, text = f"S{k}", f"typedef {word} s{k}_tag {inside}{marks} S{k};"
        if r.random() < 0.08:
            text = f"#pragma pack(push, {r.choice([1, 2, 4])})\n{text}\n#pragma pack(pop)"
        self.types.append(Type(f"S{k}", text, c, leaves, not tail))


def literal(leaf, value, c):
    if leaf.kind == "bool":
        return str(value) if c else ("true" if value else "false")
    if leaf.kind != "number" or not c:
        return repr(value)
    if -(1 << 63) < value < 1 << 63:
        return f"{value}LL"
    if 0 <= value < 1 << 64:
        return f"{value}ULL"
    if value < 0:
        return f"(-(__int128)({literal(leaf, -value - 1, c)}) - 1)"
    return f"((unsigned __int128){value >> 64}ULL << 64 | {value & (1 << 64) - 1}ULL)"


def of_c(way):
    out = ""
    for name, index in way:
        out += "." + name
        if index is not None:
            out += "".join(f"[{i}]" for i in (index if isinstance(index, tuple) else [index]))
    return out


def structs_of(module):
    """For each struct and union of a module of Opoka: its fields, with their types."""
    out = {}
    for m in re.finditer(r"pub (?:struct|union) (\w+) \{\n", module):
        fields, at, depth, start = [], m.end(), 0, m.end()
        while depth or module[at] != "}":
            depth += module[at] in "([{"
            depth -= module[at] in ")]}"
            if module[at] == "," and depth == 0:
                name, _, ty = module[start:at].strip().removeprefix("pub ").partition(":")
                fields.append((name, ty.strip()))
                start = at + 1
            at += 1
        out[m.group(1)] = fields
    return out


def find(structs, owner, way):
    """The same way in Opoka, and the type at its end, or nothing where the binder has only bytes."""
    if not way:
        return "", owner
    (name, index), rest = way[0], way[1:]
    number = re.search(r"\d+$", name).group()
    for field, ty in structs.get(owner, []):
        if re.search(r"(?<!\d)" + number + r"$", field) and not re.fullmatch(r"(part|bits|_pad)\d+", field):
            for i in [] if index is None else index if isinstance(index, tuple) else [index]:
                field += f"[{i}]"
                ty = re.fullmatch(r"\[(.*); \d+\]", ty, re.S).group(1)
            # Elements stand the other way round in the type of an array of arrays, and lie the same way.
            behind = find(structs, ty, rest)
            return behind and (f".{field}{behind[0]}", behind[1])
        if re.fullmatch(r"(part|bits)\d*", field):
            behind = find(structs, ty, way)
            if behind:
                return f".{field}{behind[0]}", behind[1]
    return None


def equal(place, ty, leaf, value):
    if leaf.kind == "pointer":
        return f"address({place}) == {value}" if ty == "Callback" else f"{place}.addr() == {value}"
    return f"{place} == {literal(leaf, value, False)}"


def assign(place, ty, leaf, value):
    if leaf.kind != "pointer":
        return f"{place} = {literal(leaf, value, False)};"
    if ty == "Callback":
        return f"{place} = c.function_at(Ptr.from_address({value}));"
    return f"{place} = {ty.split('[')[0]}.from_address({value});"


def constants(r, count):
    """Macros and enums with random values: their text, and what to compare."""
    text, names = [], []
    for k in range(count):
        roll = r.random()
        if roll < 0.35:
            value = r.randrange(-(1 << 31) + 1, 1 << 31)
            body = r.choice([f"{value}", f"({value})", f"({value - 1} + 1)", f"0x{abs(value):x}u", f"{value}L", f"(1 << {k % 31})", f"((uint8_t){value & 255})"])
        elif roll < 0.5:
            body = r.choice([f"{r.randrange(1 << 64)}ULL", f"0x{r.randrange(1 << 63):X}LL", f"(~{r.randrange(1 << 32)}UL)", f"'{chr(r.randrange(65, 91))}'", "sizeof(struct measure)", "PLAIN_SEVEN"])
        elif roll < 0.6:
            body = r.choice(["1.5", "-2.25f", "(1e10)", "0x1p-4", ".5", "3.F"])
            if not re.fullmatch(r"-?[\d.]+f?|\(1e10\)", body) or body.startswith(".") or body.endswith("."):
                body = "0.5"
        else:
            low = r.choice([-5, 0, 0, 3, 1 << 31, -(1 << 40)])
            names += [(f"E{k}_A", "whole"), (f"E{k}_B", "whole"), (f"E{k}_C", "whole")]
            text.append(f"enum e{k} {{ E{k}_A = {low}, E{k}_B, E{k}_C = E{k}_A + {r.randrange(1, 100)} }};")
            continue
        text.append(f"#define MACRO_{k} {body}")
        names.append((f"MACRO_{k}", "whole" if re.search(r"^[-(]*0x|^[^.]*$", body) and "e10" not in body else "float"))
    return "struct measure { int a; char b; };\n" + "\n".join(text) + "\n", names


def program(r, count):
    m = Maker(r)
    for _ in range(count):
        m.type()
    macros, names = constants(r, count // 2 + 1)
    header = HEAD + "\n" + macros + "\n"
    source = '#include "random.h"\n#include <string.h>\n'
    jury, asked = '#include "random.h"\n#include <stdio.h>\n#include <string.h>\n', ""
    for k, t in enumerate(m.types):
        header += f"\n{t.written}\n\nvoid set_{k}({t.c} *it);\nint check_{k}(const {t.c} *it);\nsize_t size_{k}(void);\nsize_t align_{k}(void);\n"
        if t.by_value:
            header += f"{t.c} give_{k}(void);\nint take_{k}(int before, {t.c} it, double behind);\n"
        both = []
        for n in (0, 1):
            put = "".join(f"\n    (*it){of_c(l.way)} = {'(void *)' if l.kind == 'pointer' else ''}{literal(l, l.values[n], True)};" for l in t.leaves)
            look = "".join(f"\n    if ((*it){of_c(l.way)} != {'(void *)' if l.kind == 'pointer' else ''}{literal(l, l.values[1 - n], True)}) return {i + 1};" for i, l in enumerate(t.leaves))
            both.append(f"void set_{k}({t.c} *it) {{\n    memset(it, 0, sizeof *it);{put}\n}}\nint check_{k}(const {t.c} *it) {{{look}\n    return 0;\n}}\n")
        source += both[0]
        if t.by_value:
            jury += both[1].replace(f"set_{k}", f"mine_{k}").replace(f"check_{k}", f"given_{k}")
            asked += f'    {{ {t.c} it = give_{k}(); int bad = given_{k}(&it); mine_{k}(&it); if (bad || take_{k}(77, it, 1.5)) printf("{k} "); }}\n'
        source += f"size_t size_{k}(void) {{ return sizeof({t.c}); }}\nsize_t align_{k}(void) {{ return _Alignof({t.c}); }}\n"
        if t.by_value:
            source += f"{t.c} give_{k}(void) {{ {t.c} it; set_{k}(&it); return it; }}\n"
            source += f"int take_{k}(int before, {t.c} it, double behind) {{ return before != 77 || behind != 1.5 ? -1 : check_{k}(&it); }}\n"
    for i, (name, kind) in enumerate(names):
        header += f"{'__int128' if kind == 'whole' else 'double'} constant_{i}(void);\n"
        source += f"{'__int128' if kind == 'whole' else 'double'} constant_{i}(void) {{ return {name}; }}\n"
    source += "#ifndef JURY\nvoid compare(void);\nint main(void) { compare(); return 0; }\n#endif\n"
    jury += f"int main(void) {{\n{asked}    return 0;\n}}\nvoid compare(void) {{}}\n"
    return header, source, jury, m.types, names


def user(types, names, module, most):
    """The program that uses the declarations, and the number of leaves that it cannot reach."""
    structs = structs_of(module)
    out = ["""use core.c;
use core.mem;
use core.ptr.Ptr;
use core.ptr.PtrMut;
use random;
use std.io;

fn address(f: random.Callback) effects [] -> usize {
    match f {
        Option.some(g) => { return c.address_of(g).addr(); }
        Option.none => { return 0; }
    }
}

fn wrong(ty: u32, what: static str, n: i64) effects [io, trap] {
    io.println(f"wrong: S{ty} {what} {n}");
}
"""]
    lost, calls = 0, []
    for k, t in enumerate(types):
        looks, sets = [], []
        for i, l in enumerate(t.leaves):
            there = find(structs, t.name, l.way)
            if there is None:
                lost += 1
                continue
            place, ty = there
            looks.append(f"        if not ({equal('it' + place, ty, l, l.values[0])}) {{\n            return {i + 1};\n        }}\n")
            sets.append(f"        {assign('it' + place, ty, l, l.values[1])}\n")
        whole = len(looks) == len(t.leaves)
        out.append(f"""fn check_{k}(it: &random.{t.name}) effects [] -> i64 {{
    unsafe("C has written the field of each union that is read") {{
{''.join(looks)}    }}
    return 0;
}}

fn set_{k}(it: &mut random.{t.name}) effects [] {{
    unsafe("nothing has to be destroyed in a union") {{
{''.join(sets)}    }}
}}
""")
        align = f"mem.align_of[random.{t.name}]()"
        by_value = f"""
        let given: random.{t.name} = random.give_{k}();
        if check_{k}(&given) != 0 {{
            wrong({k}, "given", check_{k}(&given));
        }}
        let taken: i64 = i64.from(random.take_{k}(77, it, 1.5));
        if whole and taken != 0 {{
            wrong({k}, "taken", taken);
        }}
""" if t.by_value and size_known(module, t.name, most) else ""
        out.append(f"""fn try_{k}() effects [alloc, block, io, trap] {{
    let whole: bool = {'true' if whole else 'false'};
    var it: random.{t.name} = random.{t.name}.default();
    unsafe("the declarations are those of the functions") {{
        if mem.size_of[random.{t.name}]() != random.size_{k}() {{
            wrong({k}, "size", i64.truncate(mem.size_of[random.{t.name}]()));
        }}
        if {align} != random.align_{k}() {{
            wrong({k}, "alignment", i64.truncate({align}));
        }}
        random.set_{k}(PtrMut.from(&mut it));
        if check_{k}(&it) != 0 {{
            wrong({k}, "written by C", check_{k}(&it));
        }}
        set_{k}(&mut it);
        let seen: i64 = i64.from(random.check_{k}(Ptr.from(&it)));
        if whole and seen != 0 {{
            wrong({k}, "written by Opoka", seen);
        }}
{by_value}    }}
}}
""")
        calls.append(f"    try_{k}();\n")
    seen = []
    for i, (name, kind) in enumerate(names):
        ty = "i128" if kind == "whole" else "f64"
        seen.append(f"        if {ty}.from(random.{name}) != random.constant_{i}() {{\n            io.println(f\"wrong: {name} {{random.{name}}}\");\n        }}\n")
    out.append("fn constants() effects [alloc, block, io, trap] {\n    unsafe(\"the functions only give numbers\") {\n" + "".join(seen) + "    }\n}\n")
    out.append("@export(\"compare\")\npub extern \"c\" fn compare() effects [alloc, block, io, trap] {\n" + "".join(calls) + "    constants();\n    io.println(f\"done\");\n}\n")
    return "\n".join(out), lost


def way_back(types, module, most):
    """A module that exports functions with the types, and a program in C that only knows its header."""
    structs = structs_of(module)
    ax = ["use core.mem;\nuse core.ptr.Ptr;\nuse random;\n"]
    c = ['#include "back.h"\n#include <stdio.h>\n']
    body = []
    for k, t in enumerate(types):
        by_value = t.by_value and size_known(module, t.name, most)
        ax.append(f'@export("bytes_{k}")\npub extern "c" fn bytes_{k}(it: Ptr[random.{t.name}]) effects [] -> usize {{\n    return it.is_null() ? 0 : mem.size_of[random.{t.name}]();\n}}\n')
        if by_value:
            ax.append(f'@export("same_{k}")\npub extern "c" fn same_{k}(it: random.{t.name}) effects [] -> random.{t.name} {{\n    return it;\n}}\n')
        c.append(f"void set_{k}({t.name} *it);\nint check_{k}(const {t.name} *it);\n")
        looks, sets, whole = "", "", True
        for i, l in enumerate(t.leaves):
            there = find(structs, t.name, l.way)
            whole &= there is not None
            if there:
                place = "it" + there[0]
                as_number = f"(uintptr_t){place}" if l.kind == "pointer" else place
                looks += f'        if ({as_number} != {literal(l, l.values[0], True)}) printf("wrong: {t.name} read {i + 1}\\n");\n'
                to = "" if l.kind != "pointer" else "(Callback)" if there[1] == "Callback" else "(void *)"
                sets += f"        {place} = {to}{literal(l, l.values[1], True)};\n"
        passed = f"        it = same_{k}(it);\n" if by_value else ""
        seen = f'        if (check_{k}(&it)) printf("wrong: {t.name} written %d\\n", check_{k}(&it));\n' if whole else ""
        body.append(f'    {{\n        {t.name} it;\n        if (sizeof it != bytes_{k}(&it)) printf("wrong: {t.name} size\\n");\n        set_{k}(&it);\n{looks}{sets}{passed}{seen}    }}\n')
    c.append("int main(void) {\n" + "".join(body) + '    printf("done\\n");\n    return 0;\n}\n')
    return "\n".join(ax), "".join(c)


def size_known(module, name, most):
    """Whether a type may travel as a parameter: this compiler refuses some with a large alignment."""
    structs = structs_of(module)
    aligns = dict((n, int(a)) for a, n in re.findall(r"@align\((\d+)\)\n(?:@.*\n)*pub (?:struct|union) (\w+)", module))
    seen, todo = set(), [name]
    while todo:
        t = todo.pop()
        if t in seen:
            continue
        seen.add(t)
        if aligns.get(t, 1) > most:
            return False
        for _, ty in structs.get(t, []):
            todo += re.findall(r"\w+", ty)
    return True


def disagree(first, second, path, runner):
    """The numbers of the types that two compilers of C do not pass in the same way."""
    out = set()
    for callee, caller in ((first, second), (second, first)):
        for cc, part in ((callee, "random"), (caller, "jury")):
            subprocess.run([*cc, "-w", "-Wno-psabi", "-c", "-DJURY", "-o", path(part + ".o"), path(part + ".c")], check=True)
        subprocess.run([*first, "-o", path("jury"), path("random.o"), path("jury.o")], check=True)
        done = run([*runner, path("jury")])
        if done.returncode != 0:
            sys.exit(f"the compilers of C cannot be compared: status {done.returncode}")
        out |= {int(x) for x in done.stdout.split()}
    return out


def run(command, **more):
    return subprocess.run(command, capture_output=True, text=True, env={**os.environ, "OPC_CACHE": "off"}, **more)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--opc", required=True)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--rounds", type=int, default=3)
    p.add_argument("--count", type=int, default=40)
    p.add_argument("--target")
    p.add_argument("--keep", help="a directory for the files of the last round")
    a = p.parse_args()
    opc = os.path.abspath(a.opc)
    if not shutil.which("clang"):
        sys.exit("`opc bind` needs Clang")
    target = ["--target", a.target] if a.target else []
    compilers, runner = [["gcc", "-O2"], ["clang", "-O1"]], []
    arm = (a.target or os.uname().machine).startswith("aarch64")
    if arm and os.uname().machine != "aarch64":
        compilers = [["aarch64-linux-gnu-gcc", "-O2"], ["clang", "--target=aarch64-linux-gnu", "-O1"]]
        runner = ["qemu-aarch64", "-L", "/usr/aarch64-linux-gnu"]
    compilers = [c for c in compilers if shutil.which(c[0])]
    ways = [[], ["--release", "--backend", "cranelift"], ["--release", "--backend", "llvm"]]
    types = leaves = lost = wrong = compared = odd = 0
    with tempfile.TemporaryDirectory() as temporary:
        directory = a.keep or temporary
        os.makedirs(directory, exist_ok=True)
        path = lambda name: os.path.join(directory, name)
        for round_ in range(a.rounds):
            place = f"seed {a.seed} round {round_}"
            header, source, jury, made, names = program(random.Random(a.seed * 1000003 + round_), a.count)
            open(path("random.h"), "w").write(header)
            open(path("random.c"), "w").write(source)
            open(path("jury.c"), "w").write(jury)
            unsure = disagree(*compilers, path, runner) if len(compilers) == 2 else set()
            odd += len(unsure)
            include = ["-I", "/usr/aarch64-linux-gnu/include"] if runner else []
            done = run([opc, "bind", *target, *include, "-o", path("random.op"), path("random.h")])
            if done.returncode != 0:
                sys.exit(f"{place}: opc bind says\n{(done.stdout + done.stderr)[:3000]}")
            ax, few = user(made, names, open(path("random.op")).read(), 32 if arm else 16)
            open(path("main.op"), "w").write(ax)
            back, back_c = way_back(made, open(path("random.op")).read(), 32 if arm else 16)
            open(path("back.op"), "w").write(back)
            open(path("back.c"), "w").write(back_c)
            done = run([opc, "header", *target, "-o", path("back.h"), path("back.op"), path("random.op")])
            if done.returncode != 0:
                sys.exit(f"{place}: opc header says\n{(done.stdout + done.stderr)[:3000]}")
            types += len(made)
            compared += len(names)
            leaves += sum(len(t.leaves) for t in made)
            lost += few
            for way in ways:
                done = run([opc, "build", *target, *way, "--object", "-o", path("ax.o"), path("main.op"), path("random.op")])
                if done.returncode != 0:
                    sys.exit(f"{place} {way}: opc says\n{(done.stdout + done.stderr)[:3000]}")
                done = run([opc, "build", *target, *way, "--object", "-o", path("back.o"), path("back.op"), path("random.op")])
                if done.returncode != 0:
                    sys.exit(f"{place} {way}: opc says about back.op\n{(done.stdout + done.stderr)[:3000]}")
                for cc in compilers:
                    done = run([*cc, "-w", "-Wno-psabi", "-DJURY", "-o", path("program"), path("random.c"), path("back.c"), path("back.o"), "-lm"])
                    if done.returncode != 0:
                        sys.exit(f"{place} {way} {cc[0]}, the way back: {done.stderr[:3000]}")
                    done = run([*runner, path("program")])
                    bad = [l + " (the way back)" for l in done.stdout.split("\n") if l.startswith("wrong")]
                    bad += [f"the way back ended with status {done.returncode} {done.stderr[:300]}"] if done.returncode != 0 or "done" not in done.stdout else []
                    wrong += len(bad)
                    if bad:
                        print(f"{place}, {' '.join(way) or 'as it is'}, {cc[0]}:")
                        print("\n".join(bad[:8]), flush=True)
                    done = run([*cc, "-w", "-Wno-psabi", "-o", path("program"), path("random.c"), path("ax.o"), "-lm"])
                    if done.returncode != 0:
                        sys.exit(f"{place} {way} {cc[0]}: {done.stderr[:3000]}")
                    done = run([*runner, path("program")])
                    lines = done.stdout.split("\n")
                    bad = [l for l in lines if l.startswith("wrong")]
                    if cc is compilers[-1]:
                        bad = [l for l in bad if not (re.search(r" (given|taken) ", l) and int(re.search(r"S(\d+)", l).group(1)) in unsure)]
                    bad += [f"it ended with status {done.returncode} {done.stderr[:300]}"] if done.returncode != 0 or "done" not in lines else []
                    wrong += len(bad)
                    if bad:
                        print(f"{place}, {' '.join(way) or 'as it is'}, {cc[0]}:")
                        print("\n".join(bad[:8]), flush=True)
    print(f"types: {types}, fields: {leaves} ({lost} of them only bytes in Opoka), constants: {compared}, each in {len(ways)} ways with {len(compilers)} compilers of C, wrong: {wrong}; the compilers of C differ about {odd}")
    sys.exit(wrong != 0)


if __name__ == "__main__":
    main()
