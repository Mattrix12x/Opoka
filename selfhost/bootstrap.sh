#!/bin/bash
# Lets the Opoka compiler compile itself: bootstrap.sh [DIRECTORY]
#
# Stage 0 is the compiler in Rust. It makes stage 1 from the sources in `src`, stage 1 makes stage 2 from the same sources, and
# stage 2 makes stage 3. Stages 2 and 3 must be equal, bit for bit, and what stage 1 writes must be what stage 0 writes.
set -e -o pipefail
cd "$(dirname "$0")"
out=${1:-/tmp/opoka-bootstrap}
opc=${OPC:-../compiler/target/release/opc}
clang=${OPC_CLANG:-clang}
mkdir -p "$out"

# Machine code from LLVM's text, as the compiler in Rust calls Clang.
finish() {
    "$clang" -fPIC -c -x ir -O3 -ffunction-sections -fdata-sections -Wno-override-module -mllvm -hoist-runtime-checks=false -o "$2.o" "$1"
    "$clang" -pie -Wl,--gc-sections -o "$2" "$2.o" -lm
    rm "$2.o"
}
step() { echo "$(date +%T) $*"; }

step "stage 0, in Rust, writes stage 1"
"$opc" emit --release --llvm . > "$out/stage1.ll"
finish "$out/stage1.ll" "$out/opc1"
step "stage 1 writes stage 2"
"$out/opc1" emit -O --llvm --package opc . > "$out/stage2.ll"
cmp "$out/stage1.ll" "$out/stage2.ll" && step "stage 1 writes what stage 0 writes"
finish "$out/stage2.ll" "$out/opc2"
step "stage 2 writes stage 3"
"$out/opc2" emit -O --llvm --package opc . > "$out/stage3.ll"
cmp "$out/stage2.ll" "$out/stage3.ll"
finish "$out/stage3.ll" "$out/opc3"
cmp "$out/opc2" "$out/opc3"
step "stages 2 and 3 are equal, bit for bit"
sha256sum "$out"/opc[123] "$out"/stage[123].ll
