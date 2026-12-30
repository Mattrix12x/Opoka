#!/usr/bin/env sh
# E1: compile and run the real-language samples (Rust, C, Zig) so that the
# token measurements are taken on valid, behaviourally equivalent programs.
# Zig is optional: set ZIG to a zig binary, or install `ziglang` from PyPI.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT

echo "rust: $(rustc --version)"
rustc --edition 2024 --test "$here/check/rust_check.rs" -o "$out/rust_check"
"$out/rust_check" --quiet

echo "c: $(clang --version | head -n 1)"
clang -std=c23 -Wall -Wextra "$here/check/c_check.c" -o "$out/c_check"
"$out/c_check"

if [ -n "${ZIG:-}" ]; then
    zig_cmd="$ZIG"
elif command -v zig >/dev/null 2>&1; then
    zig_cmd=zig
elif python3 -m ziglang version >/dev/null 2>&1; then
    zig_cmd="python3 -m ziglang"
else
    echo "zig: not found, skipping (set ZIG or pip install ziglang)"
    exit 0
fi
echo "zig: $($zig_cmd version)"
$zig_cmd test --cache-dir "$out/zig-cache" --global-cache-dir "$out/zig-global" \
    --dep geometry -Mroot="$here/check/zig_check.zig" -Mgeometry="$here/programs/03-zig.zig"
echo "all real-language samples ok"
