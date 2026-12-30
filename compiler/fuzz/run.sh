#!/bin/sh
# Builds the fuzz targets with instruments for coverage, which the usual compiler can do, and runs one:
#
#   run.sh source|lir|outside [OPTIONS OF LIBFUZZER]
#
# FUZZ_DIR is where programs, findings and the build go; /tmp/opoka-fuzz if nothing is said. The programs that a run
# starts from are the tests in tests/run, each cut down to what it needs.
set -e
cd "$(dirname "$0")"
place=${FUZZ_DIR:-/tmp/opoka-fuzz}
host=$(rustc -vV | sed -n 's/^host: //p')
flags="-sanitizer-coverage-level=3 -sanitizer-coverage-inline-8bit-counters -sanitizer-coverage-pc-table"
RUSTFLAGS="-Cpasses=sancov-module --cfg fuzzing"
for f in $flags; do RUSTFLAGS="$RUSTFLAGS -Cllvm-args=$f"; done
export RUSTFLAGS
cargo build --release --target "$host" --target-dir "$place/build"
made="$place/build/$host/release"
target=${1:-source}
[ $# -gt 0 ] && shift
[ "$target" = build ] && exit
mkdir -p "$place/$target" "$place/found"
if [ -z "$(ls "$place/$target")" ]; then
    case $target in
        source) "$made/corpus" "$place/source" ../../tests/run/*.op ;;
        lir) cp ../crates/opoka-lir/tests/*.lir "$place/lir" ;;
        outside) i=0; for f in ../../specification/protocol/*.jsonl; do i=$((i+1)); { printf '\000'; python3 -c "import json,sys
for l in open(sys.argv[1]):
    m=json.loads(l)
    if 'send' in m: print(json.dumps(m['send']))" "$f"; } > "$place/outside/$i"; done
            { printf '\001'; sed -n '/^```toml/,/^```/p' ../../docs/TOOLS.md | grep -v '^```'; } > "$place/outside/manifest"
            { printf '\003'; cat ../../stdlib/core/src/option.op; } > "$place/outside/doc" ;;
    esac
fi
exec "$made/$target" -artifact_prefix="$place/found/" -timeout=20 -rss_limit_mb=4000 -dict=words.txt "$@" "$place/$target"
