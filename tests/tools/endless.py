#!/usr/bin/env python3
"""Types that contain themselves, in every kind of type and at every place where the compiler follows the parts of a
type: it must answer, soon and without a crash. A type without a size is TYP-1; one that is behind a `Box` is right.

    python3 tests/tools/endless.py --opc PATH
"""
import argparse, collections, concurrent.futures, itertools, os, subprocess, sys, tempfile

TYPES = {
    "c": "@layout(c)\nstruct A {\n    x: u32,\n    a: INNER,\n}\n",
    "plain": "struct A {\n    x: u32,\n    a: INNER,\n}\n",
    "enum": "enum A {\n    one(INNER),\n    no,\n}\n",
    "union": "@layout(c)\nunion A {\n    x: u32,\n    a: INNER,\n}\n",
    "bits": "@layout(bits(u32))\nstruct A {\n    a: INNER,\n}\n",
    "packed": "@layout(packed)\nstruct A {\n    a: INNER,\n}\n",
    "ref": "ref struct A {\n    a: INNER,\n}\n",
    "linear": "linear struct A {\n    a: INNER,\n}\n",
    "generic": "struct A {\n    a: G[A],\n}\n\nstruct G[T] {\n    t: T,\n}\n",
    "grows": "struct A[T] {\n    x: Option[A[(T, T)]],\n}\n",
    "grows behind a box": "struct A[T] {\n    x: Option[Box[A[(T, T)]]],\n}\n",
    "grows slowly behind a box": "struct A[T] {\n    x: Option[Box[A[Option[T]]]],\n}\n",
    "behind a box": "struct A {\n    x: Option[Box[A]],\n}\n",
}
INNER = ["A", "[A; 2]", "(A, u8)", "Option[A]", "B"]
USES = {
    "declared": "",
    "derived": "",
    "to c": 'extern "c" {\n    fn go(a: TYPE) effects [];\n}\n',
    "pointer to c": 'use core.ptr.Ptr;\n\nextern "c" {\n    fn go(a: Ptr[TYPE]) effects [];\n}\n',
    "for c": 'pub extern "c" fn go(a: TYPE) effects [] {\n}\n',
    "moved": "fn f(a: TYPE) -> TYPE {\n    let b = a;\n    return b;\n}\n",
    "sent": "fn s[X: Send + Sync](x: &X) {\n}\n\nfn f(a: &TYPE) {\n    s(a);\n}\n",
    "copied": "fn s[X: Copy](x: X) {\n}\n\nfn f(a: TYPE) {\n    s(a);\n}\n",
    "matched": "fn f(a: &TYPE) -> bool {\n    match a {\n        _ => {\n            return true;\n        }\n    }\n}\n",
    "size": "const N: usize = core.mem.size_of[TYPE]();\n",
    "static": "static S: Option[TYPE] = Option.none;\n",
    "run": "@test\nfn t() {\n    let o: Option[TYPE] = Option.none;\n    assert(o.is_none());\n}\n",
}


def ask(job):
    opc, name, text, command = job
    with tempfile.TemporaryDirectory() as d:
        with open(os.path.join(d, "a.op"), "w") as f:
            f.write(text)
        try:
            r = subprocess.run([opc, *command, "a.op"], cwd=d, capture_output=True, text=True, timeout=60)
        except subprocess.TimeoutExpired:
            return name, command, "no answer after a minute"
    said = r.stdout + r.stderr
    sized = "box" in name[0]
    if "TYP-36)" in said and name[0].startswith("grows") and command[0] == "test":
        return None  # code for it would never end, and is refused
    if r.returncode not in (0, 1) or "panicked" in said or "please report" in said:
        return name, command, said[-200:]
    if command == ["check"] and ("TYP-1]" in said) == sized:
        return name, command, "TYP-1 is " + ("said" if sized else "not said")
    return None


def main():
    o = argparse.ArgumentParser(usage=__doc__)
    o.add_argument("--opc", required=True, type=os.path.abspath)
    o.add_argument("--only", default="", help="kinds of types that begin with this")
    o = o.parse_args()
    jobs = []
    for (kind, type_), inner, (use, text) in itertools.product(TYPES.items(), INNER, USES.items()):
        if not kind.startswith(o.only) or "INNER" not in type_ and inner != "A":
            continue
        here = type_.replace("INNER", inner) + ("\nstruct B {\n    a: A,\n}\n" if inner == "B" else "")
        if use == "derived":
            here = "@derive(Clone, PartialEq, Eq, Hash, Format)\n" + here
        text = text.replace("TYPE", "A[u8]" if kind.startswith("grows") else "A")
        first = text.split("\n\n", 1) if text.startswith("use ") else ["", text]
        whole = (first[0] + "\n\n" if first[0] else "") + here + "\n" + first[1]
        jobs += [(o.opc, (kind, inner, use), whole, c) for c in (["check"], ["lint"], ["test", "--native"])]
    with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as pool:
        wrong = [w for w in pool.map(ask, jobs) if w]
    for (name, command, said) in wrong[:12]:
        print(f"{', '.join(name)}: opc {' '.join(command)}: {said.strip()}")
    print(f"{len(jobs)} questions, {len(wrong)} wrong answers")
    if len(wrong) > 12:
        print(dict(collections.Counter((w[0][0], w[0][2]) for w in wrong)))
    sys.exit(1 if wrong else 0)


if __name__ == "__main__":
    main()
