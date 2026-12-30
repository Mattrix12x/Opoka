#!/usr/bin/env python3
"""Plays an editor whose user makes many mistakes, and asks the language server about random places.

usage: editor.py [--opc PATH] [--seed N] [--count N]

It ends with an error if the server stops or answers with something that is no answer. How long the slowest answer took is part of the result.
"""
import argparse
import json
import random
import subprocess
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ASKED = ["hover", "definition", "references", "documentHighlight", "completion", "rename", "prepareRename", "documentSymbol", "codeAction", "formatting"]
WRONG = ["", ".", "(", "}", "é𝄞", '"', "x", "let ", "//", "\n"]


class Server:
    def __init__(self, opc):
        self.process = subprocess.Popen([opc, "lsp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.id = 0
        self.ask("initialize", {"capabilities": {}})

    def tell(self, method, params, **more):
        text = json.dumps({"jsonrpc": "2.0", "method": method, "params": params, **more}).encode()
        self.process.stdin.write(b"Content-Length: %d\r\n\r\n" % len(text) + text)
        self.process.stdin.flush()

    def ask(self, method, params):
        self.id += 1
        self.tell(method, params, id=self.id)
        while True:
            length = 0
            while line := self.process.stdout.readline().strip():
                length = int(line.split(b":")[1])
            if not length:
                raise SystemExit(f"the server stopped at {method}: {params}")
            answer = json.loads(self.process.stdout.read(length))
            if answer.get("id") == self.id:
                assert ("result" in answer) != ("error" in answer), answer
                return answer


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--opc", default=str(ROOT / "compiler/target/release/opc"))
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--count", type=int, default=100)
    a = p.parse_args()
    r = random.Random(a.seed)
    files = [f for d in ["tests/run", "examples"] for f in sorted((ROOT / d).glob("*.op")) if f.stat().st_size < 20000]
    server, slowest, asked, answered = Server(a.opc), 0.0, 0, 0
    with tempfile.TemporaryDirectory() as folder:
        for _ in range(a.count):
            file = r.choice(files)
            text = file.read_text()
            for _ in range(r.choice([0, 1, 1, 3])):
                start = r.randrange(len(text))
                text = text[:start] + r.choice(WRONG) + text[start + r.randrange(12):]
            uri = (Path(folder) / file.name).as_uri()
            server.tell("textDocument/didOpen", {"textDocument": {"uri": uri, "languageId": "opoka", "version": 1, "text": text}})
            lines = text.split("\n")
            for _ in range(6):
                line = r.randrange(len(lines))
                place = {"line": line, "character": r.randrange(len(lines[line]) + 2)}
                more = {"newName": "other", "range": {"start": place, "end": {"line": line + 1, "character": 0}}, "context": {"diagnostics": []}}
                began = time.time()
                answer = server.ask("textDocument/" + r.choice(ASKED), {"textDocument": {"uri": uri}, "position": place, **more})
                slowest = max(slowest, time.time() - began)
                asked, answered = asked + 1, answered + bool(answer.get("result"))
    print(f"{asked} questions, {answered} with something to say, the slowest after {slowest:.2f} s")


if __name__ == "__main__":
    main()
