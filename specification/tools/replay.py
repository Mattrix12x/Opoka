#!/usr/bin/env python3
"""Plays the conversations in specification/protocol/ against a server (chapter 14, PRO-19).

usage: replay.py COMMAND [ARGUMENT...]      for example: replay.py opc serve

The client is a script, not a model. It shows that a server speaks the protocol, and nothing about
how well a model uses it.
"""
import json
import subprocess
import sys
from pathlib import Path

CONVERSATIONS = Path(__file__).resolve().parent.parent / "protocol"


def mismatch(want, got, at="response"):
    """Where `got` lacks something that `want` has, or None."""
    if isinstance(want, dict) and isinstance(got, dict):
        for key, value in want.items():
            if key not in got:
                return f"{at}.{key} is missing"
            problem = mismatch(value, got[key], f"{at}.{key}")
            if problem:
                return problem
        return None
    if isinstance(want, list) and isinstance(got, list):
        if len(want) != len(got):
            return f"{at} has {len(got)} elements, expected {len(want)}: {json.dumps(got)[:300]}"
        problems = (mismatch(w, g, f"{at}[{i}]") for i, (w, g) in enumerate(zip(want, got)))
        return next((p for p in problems if p), None)
    same = type(want) is type(got) and want == got
    return None if same else f"{at} is {json.dumps(got)[:300]}, expected {json.dumps(want)[:300]}"


class Server:
    def __init__(self, command):
        self.process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        text=True, encoding="utf-8")

    def send(self, line):
        self.process.stdin.write(line + "\n")
        self.process.stdin.flush()

    def receive(self):
        line = self.process.stdout.readline()
        return json.loads(line) if line else {"closed": True}

    def close(self):
        self.process.stdin.close()
        return self.process.wait(timeout=10)


def play(path, command):
    """Plays one file on a new server. Returns the number of responses checked and the problems."""
    server, checked, problems = Server(command), 0, []
    for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        step = json.loads(line)
        if "send" in step:
            server.send(json.dumps(step["send"]))
        elif "send_text" in step:
            server.send(step["send_text"])
        elif "expect" in step:
            checked += 1
            problem = mismatch(step["expect"], server.receive())
            if problem:
                problems.append(f"{path.name}:{number}: {problem}")
        elif "expect_none" in step:
            # The answer to one more request is the next thing that arrives.
            checked += 1
            server.send('{"jsonrpc": "2.0", "id": "next", "method": "describe"}')
            if server.receive().get("id") != "next":
                problems.append(f"{path.name}:{number}: there was an answer")
        elif "note" not in step:
            problems.append(f"{path.name}:{number}: unknown step {line[:60]}")
    if server.close() != 0:
        problems.append(f"{path.name}: the server failed")
    return checked, problems


def main():
    command = sys.argv[1:]
    if not command:
        sys.exit(__doc__)
    total, problems = 0, []
    for path in sorted(CONVERSATIONS.glob("*.jsonl")):
        checked, found = play(path, command)
        total += checked
        problems += found
    print("\n".join(problems) or f"ok: {total} responses match")
    sys.exit(bool(problems))


if __name__ == "__main__":
    main()
