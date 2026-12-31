#!/usr/bin/env python3
"""Makes one file of a program that uses the package `page`: an HTML file, or with `--windows` a program for Windows. It has
everything in it, so a double click starts it. The HTML file can also be put on any web server.

    python3 web/make.py [--windows] [--opc PATH] [--title TEXT] [--fast] [--stack BYTES] PACKAGE [OUT]

PACKAGE is a directory with an `opoka.toml`. `--fast` leaves out the optimiser.
"""

import argparse
import base64
import html
import json
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--opc", default="opc")
    p.add_argument("--windows", action="store_true", help="a program with a window of its own, `.exe`")
    p.add_argument("--title")
    p.add_argument("--fast", action="store_true")
    p.add_argument("--stack", type=int, default=1 << 20, help="bytes for the stack; a program with `opc.live` needs 33554432")
    p.add_argument("package", type=pathlib.Path)
    p.add_argument("out", nargs="?", type=pathlib.Path)
    a = p.parse_args()
    name = a.package.resolve().name
    if a.windows:
        return for_windows(a, name)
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


def for_windows(a, name):
    """The package is a library. Around it goes a program of three lines, which opens the window."""
    out = (a.out or pathlib.Path(name + ".exe")).resolve()
    title = a.title or name
    path = lambda p: json.dumps(str(p.resolve()))
    with tempfile.TemporaryDirectory() as d:
        d = pathlib.Path(d)
        (d / "src").mkdir()
        (d / "opoka.toml").write_text(f"""[package]
name = "window"
version = "0.1.0"
language = "0.1"
kind = "executable"
unsafe = false

[dependencies]
{name} = {{ path = {path(a.package)} }}
page_windows = {{ path = {path(HERE / "page_windows")} }}
""")
        (d / "src" / "main.op").write_text("fn main() effects [alloc, block, io, trap] {\n    page_windows.run(" + json.dumps(title, ensure_ascii=False) + ");\n}\n")
        way = [] if a.fast else ["--release"]
        done = subprocess.run([a.opc, "build", "--target", "x86_64-windows", "--window", *way, "--stack", str(a.stack), "-o", str(out), str(d)])
        if done.returncode:
            sys.exit(done.returncode)
    print(f"{out}: {out.stat().st_size // 1024} KiB")


main()
