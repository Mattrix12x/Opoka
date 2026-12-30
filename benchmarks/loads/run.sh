#!/bin/sh
# Builds and times the three loads in Opoka and in C. OPC and CC name the compilers.
set -e
cd "$(dirname "$0")"
opc="${OPC:-../../compiler/target/release/opc}"
out="$(mktemp -d)"
trap 'rm -rf "$out"' EXIT
"$opc" build -o "$out/opoka" loads.op
"${CC:-cc}" -O2 -o "$out/c" loads.c
for program in opoka c opoka c opoka c; do
    start="$(date +%s%N)"
    "$out/$program" > "$out/$program.txt"
    end="$(date +%s%N)"
    echo "$program: $(( (end - start) / 1000000 )) ms: $(cat "$out/$program.txt")"
done
