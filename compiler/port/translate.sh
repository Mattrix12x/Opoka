#!/bin/bash
# Writes `selfhost/src` and `selfhost/data` again from the sources in Rust: translate.sh RUST_LIBRARY
#
# RUST_LIBRARY is the directory `library` of the sources of Rust 1.97.0, which rust-analyzer's libraries read to know the types.
set -e
cd "$(dirname "$0")"
cargo build
./target/debug/opoka-port --rust-src "${1:?the directory of the sources of the Rust library}" --out ../../selfhost/src
python3 - <<'P'
import os, re
root = "../../selfhost"
files = sorted(os.path.relpath(os.path.join(d, f), root) for d, _, names in os.walk(root + "/data") for f in names)
p = root + "/opoka.toml"
s = open(p).read()
s = s[:s.index("[build]")] + "[build]\ninputs = [\n" + "".join(f'    "{f}",\n' for f in files) + "]\n"
open(p, "w").write(s)
P
