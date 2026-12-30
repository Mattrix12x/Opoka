#!/bin/bash
# Builds the module in this directory for a Linux kernel, starts that kernel in QEMU and loads the module twice:
# once as it is, and once so that it traps.
#
# usage: run.sh OPC HEADERS KERNEL BUSYBOX
#   OPC      the compiler
#   HEADERS  the directory with the headers and the build files of the kernel, as in /usr/src
#   KERNEL   its image, as in /boot
#   BUSYBOX  a `busybox` that needs no libraries
set -e
opc=$(realpath "$1"); headers=$(realpath "$2"); kernel=$(realpath "$3"); busybox=$(realpath "$4")
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/module" "$work/root/bin"
cp "$here/glue.c" "$work/module"
printf 'obj-m := opmod.o\naxmod-objs := glue.o code.o\n' > "$work/module/Makefile"
"$opc" build --target x86_64-kernel --release --object -o "$work/module/code.o_shipped" "$here/code.op"
touch "$work/module/.code.o.cmd"
make -s -C "$headers" "M=$work/module" modules
cp "$work/module/opmod.ko" "$work/root"
cp "$busybox" "$work/root/bin/busybox"
cat > "$work/root/init" <<'END'
#!/bin/busybox sh
/bin/busybox mkdir -p /proc
/bin/busybox mount -t proc proc /proc
echo "--- load and unload"
/bin/busybox insmod /opmod.ko n=5
/bin/busybox rmmod opmod
echo "--- load, with an index that is too large"
/bin/busybox insmod /opmod.ko n=500 wrong=4
echo "--- the system goes on"
/bin/busybox poweroff -f
END
chmod +x "$work/root/init"
# The archive that Linux unpacks as its first files, in the format `newc` of cpio.
python3 - "$work/root" > "$work/root.cpio" <<'END'
import os, sys

def entry(name, mode, data=b""):
    name = name.encode() + b"\0"
    entry.count += 1
    fields = [entry.count, mode, 0, 0, 1, 0, len(data), 0, 0, 0, 0, len(name), 0]
    head = b"070701" + b"".join(b"%08X" % f for f in fields) + name
    for part in (head, data):
        sys.stdout.buffer.write(part + b"\0" * (-len(part) % 4))

entry.count = 0
for at, _, files in sorted(os.walk(sys.argv[1])):
    here = os.path.relpath(at, sys.argv[1])
    if here != ".":
        entry(here, 0o40755)
    for name in sorted(files):
        path = os.path.join(at, name)
        entry(os.path.normpath(os.path.join(here, name)), 0o100000 | os.stat(path).st_mode & 0o777, open(path, "rb").read())
entry("TRAILER!!!", 0)
END
timeout 300 qemu-system-x86_64 -m 512 -display none -monitor none -serial stdio -no-reboot -kernel "$kernel" \
    -initrd "$work/root.cpio" -append "console=ttyS0 quiet loglevel=7 panic=-1 nokaslr" \
    | tr -d '\r' | grep -aE '^---|opoka:|kernel BUG|\[opmod\]$|Kernel panic|Unknown symbol'
