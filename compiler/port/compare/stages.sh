# compares every stage of the Opoka compiler with the Rust compiler: stages.sh [opc1] [files..]
ulimit -s unlimited; cd "$(dirname "$0")/../../.."; A=compiler/target/release/opc; X=${1:-/tmp/op/opc1}; shift
same=0; bad=0; : > /tmp/op/stagesbad
[ $# -gt 0 ] || set -- $(ls examples/*.op tests/run/*.op tests/traps/*.op tests/hosted/*.op tests/races/*.op tests/native/*.op benchmarks/*/*.op benchmarks/*/*/*.op 2>/dev/null)
for f in "$@"; do
  n=$(basename $f .op); t=; grep -q "^fn main()" $f || t=--tests
  $A emit $t $f > /tmp/op/r_lir 2>/tmp/op/r_err || { echo "skip $f: $(head -1 /tmp/op/r_err)"; continue; }
  for m in "--mir" "" "--llvm" "-O" "-O --llvm"; do
    case "$m" in *-O*) $A emit --release $t ${m/-O/} $f > /tmp/op/r 2>&1;; *) $A emit $t $m $f > /tmp/op/r 2>&1;; esac
    timeout 120 $X emit $t $m $n=$f > /tmp/op/a 2>&1; c=$?
    if cmp -s /tmp/op/a /tmp/op/r; then same=$((same+1)); else bad=$((bad+1)); echo "DIFF $f '$m' exit $c" | tee -a /tmp/op/stagesbad; fi
  done
done
echo "same $same different $bad"
