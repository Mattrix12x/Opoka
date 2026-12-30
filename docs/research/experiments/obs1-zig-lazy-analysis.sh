#!/usr/bin/env sh
# Observation O1 (RESEARCH.md §2.4): Zig only analyses declarations that are
# referenced, so a file containing a type error can still compile.
# Observed with Zig 0.17.1 (PyPI `ziglang`). Exit status 0 means the observation held.
set -eu
zig=${ZIG:-"python3 -m ziglang"}
d=$(mktemp -d)
trap 'rm -rf "$d"' EXIT
cat > "$d/lazy.zig" <<'EOF'
pub fn unused() u32 {
    const x: u32 = "this is not a u32";
    return x;
}
pub export fn used() u32 {
    return 1;
}
EOF
sed 's/return 1;/return unused();/' "$d/lazy.zig" > "$d/ref.zig"
echo "zig $($zig version)"
$zig build-obj "$d/lazy.zig" -femit-bin="$d/lazy.o" --cache-dir "$d/c" --global-cache-dir "$d/g"
test -f "$d/lazy.o" && echo "unreferenced type error: object emitted, no diagnostic"
if $zig build-obj "$d/ref.zig" -femit-bin="$d/ref.o" --cache-dir "$d/c" --global-cache-dir "$d/g" 2>/dev/null; then
    echo "unexpected: referenced type error was accepted"; exit 1
fi
echo "referenced type error: rejected"
