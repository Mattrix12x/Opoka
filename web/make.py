#!/usr/bin/env python3
"""Makes one HTML file of a program that uses the package `page`. It has everything in it, so a double click starts it, and
it can be put on any web server.

    python3 web/make.py [--opc PATH] [--title TEXT] [--fast] [--stack BYTES] PACKAGE [OUT.html]

PACKAGE is a directory with an `opoka.toml`. `--fast` leaves out the optimiser.
"""

import argparse
import base64
import html
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--opc", default="opc")
    p.add_argument("--title")
    p.add_argument("--fast", action="store_true")
    p.add_argument("--stack", type=int, default=1 << 20, help="bytes for the stack; a program with `opc.live` needs 33554432")
    p.add_argument("package", type=pathlib.Path)
    p.add_argument("out", nargs="?", type=pathlib.Path)
    a = p.parse_args()
    name = a.package.resolve().name
    out = a.out or pathlib.Path(name + ".html")
    with tempfile.TemporaryDirectory() as d:
        module = pathlib.Path(d) / "program.wasm"
        way = [] if a.fast else ["--release"]
        done = subprocess.run([a.opc, "build", "--shared", "--target", "wasm64-none", *way, "--stack", str(a.stack), "-o", str(module), str(a.package)])
        if done.returncode:
            sys.exit(done.returncode)
        program = module.read_bytes()
    parts = {"title": html.escape(a.title or name), "host": (HERE / "host.js").read_text(), "program": base64.b64encode(program).decode()}
    text = (HERE / "page.html").read_text()
    for key, value in parts.items():
        text = text.replace("{" + key + "}", value, 1)
    out.write_text(text)
    print(f"{out}: {len(text) // 1024} KiB, of which the program is {len(program) // 1024} KiB")


main()
