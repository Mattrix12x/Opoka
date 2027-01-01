# Targets

What Opoka programs can run on, what `opc` makes for each machine, and how to run a program where no
operating system is. The rules of the language are in chapters 10 and 11 of the specification. Why things
are as they are is in `TECHNICAL_DECISIONS.md`, TD-095 to TD-106 and TD-192 to TD-194.

## 1. The machines

`opc targets` lists them, and `--target NAME` chooses one. Without it, programs are for the machine that the
compiler runs on.

| Target | For | Machine code | Tested |
|---|---|---|---|
| `x86_64-linux` | programs that use Linux and its C library | yes | on this machine |
| `aarch64-linux` | the same on 64-bit ARM | yes | in `qemu-aarch64` |
| `x86_64-none` | programs without an operating system | yes | on QEMU's PC |
| `aarch64-none` | the same on 64-bit ARM | yes | on QEMU's machine `virt` |
| `wasm64-none` | WebAssembly: pages in a browser, and other hosts (§9) | yes, with LLVM | in Node 22 |
| `x86_64-kernel`, `aarch64-kernel` | code that is part of a kernel (§5) | yes | on both machines, and in Linux 6.8 |
| `x86_64-windows` | programs for Windows 10 and 11 (§10) | yes, with LLVM | in Wine 9 |
| `…-macos`, `aarch64-windows` | | no: programs are checked and interpreted | |

No ARM hardware was at hand. Everything about ARM has been seen in an emulator only.

Both ways to machine code, Cranelift and LLVM, make it for the six targets with registers that are Linux or no system at all. Cranelift does not write
WebAssembly, and nothing for Windows. The same tests run
everywhere: 112 tests of the language and the library in each of three ways (as it is, optimised by Cranelift,
optimised by LLVM), for both Linux targets and both targets without a system. `tests/tools/behaviour.py`
compares random functions made of all operations with the interpreter of LIR, also for `aarch64-linux`.

A program can ask what it is for: `@cfg(os("none"))`, `@cfg(arch("aarch64"))`, `@cfg(target_feature("avx2"))`
(CMP-7). `opc check --target NAME` checks a program for a machine without making code for it.

## 2. What is made

| Command | Result |
|---|---|
| `opc build` | an executable; without a system, an ELF file that a loader or an emulator starts (§3) |
| `opc build --object` | an object file |
| `opc build --archive` | a static library, `.a` |
| `opc build --shared` | a library that programs load, `.so`; only with an operating system. For `wasm64-none`, a module that a page loads, `.wasm`; for Windows, a `.dll` |

An object file and a library have what the program exports (`@export`, ATT-6), and show nothing else to a
linker. Two Opoka libraries in one program do not disturb each other, even if both contain the same modules.
`tests/ffi/library/` has two libraries and a C program that uses them.

Files that end with `.o`, `.a` and `.s`, and for Windows with `.obj`, `.lib` and `.dll`, can stand among the modules on the command line. They become part of
what is made:

```sh
opc build --target aarch64-none kernel.op boot.s driver.a
```

Without a system there is no library of a C compiler either. What machine code calls, such as `memcpy` or
`__umodti3` for the remainder of 128-bit numbers, comes from `core.support`, which is written in Opoka. `opc`
adds the functions that something asks for. They are weak symbols, so a program or a kernel that has its own
`memcpy` keeps it.

## 3. Programs without an operating system

### What the program says

```opoka
use core.trap.TrapReport;

/// The program starts here. It never returns, because there is nowhere to return to.
@entry
fn start() effects [io, trap] -> never {
    loop {
    }
}

/// What to do when the program traps: `report` has the reason and the place, as texts.
@trap_handler
fn trapped(report: &TrapReport) effects [io] -> never {
    loop {
    }
}
```

These two are needed (ATT-8). A program that uses `Vec`, `Box` or `String` also marks a static as
`@global_allocator`. `core` and `alloc` work as usual, and `std` needs a system (MOD-5). There is no `main`.

`tests/freestanding/` has complete programs: `board.op` writes to the serial port of both machines and brings a PC
from its 32-bit mode to 64 bits, `hello.op` traps on purpose, `bump.op` is an allocator in 60 lines, and
`interrupts.op` handles a clock and exceptions. `hello.op` with `board.op` is 628 bytes of code for ARM and
578 for a PC, with `--release`.

### Running it

`opc run` starts what it has made in the emulator that `OPC_RUNNER` names:

```sh
export OPC_RUNNER="qemu-system-aarch64 -M virt -cpu cortex-a57 -display none -serial stdio -semihosting -kernel"
opc run --target aarch64-none board.op hello.op

export OPC_RUNNER="qemu-system-x86_64 -display none -serial stdio -device isa-debug-exit,iobase=0xf4,iosize=4 -kernel"
opc run --target x86_64-none board.op hello.op
```

`opc test --target aarch64-none FILE` runs tests in the interpreter, with everything that `@cfg` chooses for that
machine. Machine code cannot run single tests there, because nothing starts them one by one.

### What `opc` adds

A **start**, unless the program exports `_start`. It sets the stack, switches floats and vectors on, clears the
data that begins with zeros, and calls the function marked `@entry`. On ARM it goes from the level of a hypervisor
(EL2) to that of a system (EL1) if the machine starts it there. It does not start from EL3. On x86-64 the processor
must be in its 64-bit mode already, with tables of pages. The machine or a loader does that, or a part of the program
itself: `board.op` has about 40 instructions for it.

A **linker script**, unless `--script FILE` gives one. It puts the start first, then the stack, the code, constants
and data.

| Option | Meaning | Usually |
|---|---|---|
| `--at ADDRESS` | where the first byte goes; a multiple of 4096 | `0x100000` on x86-64, `0x40080000` on ARM |
| `--stack BYTES` | the size of the stack | 65536 |
| `--script FILE` | another script | |

The script defines `__image_start`, `__stack_bottom`, `__stack_top`, `__text_start`, `__rodata_start`, `__data_start`, `__bss_start`,
`__bss_end` and `__image_end`. Code, constants and data each begin at a page and end where the next one begins, so that a kernel can protect them. A program names
them as foreign statics: `extern "c" { @link_name("__image_end") static END: u8; }`. A script of your own has to define
the middle three if the usual start is used. `tests/freestanding/parts/` has a program with its own start and its own
script.

`@section("name")` puts a function or a static in a section, which stays in the program even if nothing refers to it
(ATT-9). `@align(4096)` works for functions and statics too.

### What is different

- **Every access to memory is aligned on ARM.** While there are no tables of pages, ARM processors treat all
  memory as that of devices, where an address must be a multiple of the size. Reads and writes of values that are not
  aligned, such as fields of `@layout(packed)` structs, become several smaller ones. This also holds after the program
  has switched its tables on.
- **An exhausted stack is not noticed.** With an operating system, a page without memory guards the end of the stack.
  Here, the stack grows down into the start code, which nobody needs again, and then out of the program.
- **Nothing unwinds**, so there are no tables for that. Traps end in the trap handler.
- **No red zone.** An interrupt uses the stack of the code that it interrupts, so nothing is kept behind the end of the
  stack.
- **The interpreter** knows neither devices nor assembly. It runs the tests of everything else.

## 4. Interrupts and instructions

`@interrupt` makes a function that the processor calls (ATT-7). It saves every register that code can change, also
those for floats and vectors, and ends with the right instruction. `fn(frame: &mut core.arch.InterruptFrame)` gets the
registers of the interrupted code and can change them. On x86-64, a second parameter `error: u64` is for the exceptions
that have an error code.

Nothing in the program can call such a function. Assembly names it to put its address in the processor's table:
`asm("lea {0}, [rip + {1}]", out(reg) at, in(sym) on_tick)`. On ARM, a function that is `@naked` and `@align(2048)` can be
the table itself. `interrupts.op` has both. Handlers on ARM run at EL1.

`@naked` functions are their assembly alone (ATT-13), for boot code and for changes from one thread to another.

Assembly for x86-64 is in Intel's syntax, and for ARM in ARM's. The operands of a block name registers by these classes:
`reg`, `reg_abcd` and `xmm_reg` on x86-64, `reg` and `vreg` on ARM, and `sym` for the name of a function or a static.

## 5. Code for a kernel

A kernel shares its processor with the programs that it runs, and their floats and vectors are in the registers while
it works. `x86_64-kernel` and `aarch64-kernel` make code that leaves these registers alone. Everything else is as in
`x86_64-none` and `aarch64-none`:

- A program with an `f32` or an `f64` in it is refused, with the place.
- Neither backend uses vectors for anything else, such as for copying memory. The tests look at each instruction of a
  program that is made of 35 tests, and run another one that watches the registers while it works and takes exceptions.
- Handlers of interrupts do not save those registers, which makes them shorter.
- Features of processors that need vectors are refused. `popcnt`, `lse` and others that do not are fine.

`opc build --target x86_64-kernel --object` makes an object file that can be linked into a kernel written in C. All its
references are relative or plain addresses, without tables of addresses, which is what kernels load.

`tests/freestanding/linux/` is a **module for Linux**. `code.op` allocates memory with `kmalloc`, sorts, calculates with
128-bit numbers and formats a text. `glue.c` has what only C can say, because the kernel's own interface consists of
macros. `run.sh` builds the module with the build system of the kernel, starts Linux in QEMU and loads it twice. This is
from Ubuntu's Linux 6.8.0-163 on 2026-12-23:

```text
--- load and unload
opoka: 5 numbers from 306 to 853, product 21722392189512 mod 1000003 = 22531
opoka: blocks that are left: 0
opoka: bye
--- load, with an index that is too large
opoka: code:106:8
opoka: trap: index out of bounds
kernel BUG at .../glue.c:42!
 code.trapped.34+0x1d/0x20 [opmod]
 ? core.trap.report_trap.9+0x22/0x30 [opmod]
 ? op_break+0x4a/0x70 [opmod]
--- the system goes on
```

A trap in the module stops the thread that has loaded it, and the rest of the system goes on.

## 6. What a processor has

Processors of one kind differ. `--features` and `--cpu` say what all of a program may use, and `@target_feature` what
one function may use.

```sh
opc build --release --features avx2,fma program.op     # needs a processor with both
opc build --release --cpu x86-64-v3 program.op         # what this level or this processor has
opc run --release --cpu native program.op              # this machine
```

`--cpu` takes the names that Clang knows, because it asks Clang what they have. Programs see all of that with
`@cfg(target_feature("avx2"))`. LLVM uses every feature, and Cranelift some of those for x86-64 and `lse` for ARM.

A program that runs everywhere and is fast where it can be asks at run time:

```opoka
use core.arch.has_feature;

/// For every processor.
fn sum_usual(list: Span[u32]) effects [] -> u32 {
    var total: u32 = 0;
    for x in list {
        total = total.wrapping_add(*x);
    }
    return total;
}

/// The same work, with registers for 8 numbers at once.
@cfg(arch("x86_64"))
@target_feature("avx2")
fn sum_wide(list: Span[u32]) effects [] -> u32 {
    return sum_usual(list);
}

@cfg(arch("x86_64"))
fn sum(list: Span[u32]) effects [] -> u32 {
    if has_feature("avx2") {
        unsafe("the processor has just said so") {
            return sum_wide(list);
        }
    }
    return sum_usual(list);
}
```

A call of such a function from one without the feature is unsafe (UNS-7). `has_feature` asks the processor once, with
`cpuid` on x86-64 and the registers `ID_AA64…` on ARM, which Linux answers for since version 4.11. The answer is `false` for
AVX if the system does not keep its registers. The tests compare it with `/proc/cpuinfo` and with Clang on this machine,
and with Clang for five ARM processors that QEMU can be.

| | Features that programs can name |
|---|---|
| x86-64 | `sse3` `ssse3` `sse4.1` `sse4.2` `popcnt` `cmpxchg16b` `movbe` `lzcnt` `bmi1` `bmi2` `aes` `pclmulqdq` `sha` `rdrand` `rdseed` `adx` `avx` `f16c` `fma` `avx2` `avx512f` `avx512cd` `avx512bw` `avx512dq` `avx512vl` `avx512vbmi` `avx512bitalg` `avx512vpopcntdq` |
| ARM | `lse` `crc` `aes` `sha2` `sha3` `rdm` `dotprod` `fp16` `i8mm` `bf16` `rcpc` `paca` `bti` `sve` `sve2` |

`sve` and `sve2` cannot be used without a system yet, because handlers of interrupts do not save their registers.

## 7. The tools

`opc` makes object files itself or with Clang, and needs a C compiler to link them and to assemble inline assembly.

| Variable | Names |
|---|---|
| `OPC_CC` | the C compiler for the target, with options, such as `clang --target=aarch64-unknown-none-elf -fuse-ld=lld` |
| `CC` | the same for the machine that the compiler runs on; otherwise `cc` |
| `OPC_CLANG` | the Clang that compiles LLVM IR; otherwise `clang`. Version 16 or later |
| `OPC_RUNNER` | what runs a program that this machine cannot run, with options |
| `OPC_LLD` | LLVM's linker for Windows; otherwise `lld-link` |
| `OPC_DLLS` | where the DLLs of Windows or of Wine are (§10) |

For another machine, `opc` looks for GNU's compiler (`aarch64-linux-gnu-gcc`), and then for a `clang` with `ld.lld`.
The programs of the tests are linked with both. Programs for another Linux run in `qemu-aarch64` without further options.
On Debian and Ubuntu, `apt install gcc-aarch64-linux-gnu qemu-user qemu-system-arm qemu-system-x86` brings everything for
the tests. Without these packages, the tests say what they leave out.

An object file for a target without a system needs none of this, except for a program with inline assembly that
Cranelift compiles.

## 8. Other machines

What the compiler knows about a target is in the crate `opoka-target`: its name, what LLVM and Cranelift call it, the
size of an address, whether memory has to be aligned, and what its processors can have. The other places that name a kind
of processor are few: its registers and its start in `opoka-asm`, a hint for loops that wait and the names of flags in
the LLVM backend, the address of a program and the place of the C library in `opoka-link`, and `core.arch`.

Two more machines have been tried, to see whether that holds. The trial for RISC-V is a patch in [trials/](trials/) for the
commit `383b16b`. It is evidence and not part of the compiler.

**RISC-V (64 bits, Linux)** took 277 lines, 80 of them for its registers. All 112 tests passed in each of the three
ways in `qemu-riscv64`, and 277 functions made of all operations behaved as in the interpreter. What was learned:

- Cranelift 0.138 has no arithmetic that reports overflow for RISC-V. The patch builds it from comparisons.
- C code expects numbers of 32 bits to be extended to 64 on RISC-V. The patch does not do that yet, and one of six
  results of the test with C is wrong with LLVM for that reason.
- Missing for a full target: the start and the handlers of interrupts, kernels, features, and the tests on a machine
  without a system.

**WebAssembly with 64-bit addresses** took 519 lines. It has been a target of its own since 2026-12-31 (§9, TD-192).

**32-bit addresses** are what most WebAssembly, small ARM processors (Cortex-M) and small RISC-V processors have.
The compiler assumes 64 bits: `usize` in the types and the layouts, addresses and lengths in LIR and its interpreter,
the optimiser's knowledge about addresses, and the interpreter of programs. This is the largest step towards
any of them, and should be done once for all.

**Processors that store the high byte first** (s390x, some PowerPC) are not planned. The compiler writes constants with
the low byte first in several places.

The order that follows from this: RISC-V with 64 bits is nearest, then 32-bit addresses.

## 9. WebAssembly

```sh
opc build --shared --target wasm64-none --release -o game.wasm game.op
```

makes a module that a page in a browser loads. It needs `clang` with LLVM's linker `wasm-ld`; Cranelift makes no WebAssembly.

- **The page calls the program.** It can call what the module exports (`@export`, with `extern "c"`), and `memory` is there too.
- **The program calls the page.** Every function in an `extern "c"` block that is not linked is an import from the module `env`. If the
  page does not have it, the browser says so when it loads the module.
- As every program without a system, it has a `@trap_handler`, and a `@global_allocator` if it uses `Global` (§3). `std` is not there.
- Without `--shared`, the program has an `@entry`, and the page calls it as `_start`. It never returns, so the page ends it with an
  exception. That is for tests; a page has to go on.
- `--stack SIZE` says how large the stack is, 1 MiB if nothing does. It lies below everything else, so one that grows too large ends
  the program and changes nothing.

Addresses and `usize` have 64 bits, so for JavaScript they are of the type `BigInt`. `Number(at)` makes an index of one. Structs travel by the
rules of C for WebAssembly: one that is a single number travels as that number, and every other one by its address.

### Pictures, sound and keys

The package `web/page` gives a program what games and other moving pages need: triangles and shaders through WebGL 2, sound that the
program calculates, the keyboard, the mouse and gamepads, a place to keep things until the next visit, and a heap. A program that uses
it has no `unsafe` code. `web/host.js` is its other side, in JavaScript. `web/waves` is a small program with it:

```sh
python3 web/make.py --opc compiler/target/release/opc web/waves waves.html
```

makes one HTML file with everything in it, which starts with a double click. If the program traps, the page shows why and where.

Some more packages build on it or stand beside it, all without `unsafe` code: `web/flat` draws text from TrueType fonts, boxes and pictures over what is there;
`web/solid` moves balls and blocks as in reality, and has the mathematics for three dimensions, but no
triangles as shapes and no joints between bodies; and `web/tone` calculates sounds and music. `web/heap` and `web/tones` are examples with them.

### Opoka inside of a program

The compiler in Opoka is a package that other programs can use. Its module `opc.live` checks a text that somebody writes while the
program runs, says what is wrong with it, and calls its functions:

```
let rules: [Rule; 1] = [Rule(name: "gravity", numbers: 1)];
let world: Live = live.understand(text, rules.span()) catch problems => { .. };
let called: Called = world.call("gravity", [2.5].span(), 100_000) catch why => { .. };
```

The text has memory of its own, no files and no network, and only so many steps, so it cannot disturb the program. In a page, an
edit takes some 5 ms after the first one, and a small function a quarter of a microsecond (Node 22, 2026-12-31). The program
grows by 12 MB, or 3.4 MB as a server sends it, and needs a stack of 32 MiB: `--stack 33554432`. `tests/browser/live` shows it.

### What is not there

There are no threads, no assembly and no interrupts. Vectors (`core.simd`) become those of WebAssembly.

Chrome and Edge run it since version 133 and Firefox since 134. Safari does not (seen on 2026-12-31). Node 22 needs
`--experimental-wasm-memory64`. `OPC_RUNNER` names what `opc run` starts, as in the tests:

```sh
OPC_RUNNER="node --experimental-wasm-memory64 tests/browser/host.mjs" \
    opc run --target wasm64-none tests/freestanding/board.op tests/freestanding/hello.op
```

`compiler/crates/opoka-driver/tests/browser.rs` runs all tests of the language in `tests/run` there, as they are and optimised, and
compares how values travel to C with what Clang does.

## 10. Windows

```sh
opc build --target x86_64-windows --release -o hello.exe hello.op
```

makes a program that needs nothing else: no installer, no C library, no files of a compiler. A small one has 6 KB. It needs `clang` with LLVM's
linker `lld-link`, and none of Microsoft's tools. All of this was done on Linux; `opc build` on Windows itself was not tried yet.

- **What `std` asks a system for** is written in Opoka too, on top of `kernel32.dll` and `bcrypt.dll`: `stdlib/std/src/windows.op`. It gives the functions of
  POSIX that `std.sys` calls, and `opc` adds those that a program uses. So files, directories, threads, locks, tasks, time and
  random numbers are the same as on Linux. Texts are UTF-8 for the program and UTF-16 for Windows.
- **DLLs** are asked for by name: `-l user32`, `link = ["user32"]` in `opoka.toml`, or the file itself, `opc build … main.op other.dll`. `opc` looks into the DLL
  and makes the library that a linker wants. On Linux it looks into those of Wine; `OPC_DLLS` names other directories, separated as in `PATH`. A `NAME.lib` in a directory
  of `-L` comes first.
- `--window` makes a program that gets no console. If it traps and nobody can see its messages, a box shows the last of them.
- `--stack SIZE` says how large the stack of `main` is, and 8 MiB otherwise.
- `--shared` makes a DLL, and `--archive` a `.lib` for programs that are linked with it.
- `opc run` and `opc test` start `wine` on Linux, or what `OPC_RUNNER` names.

Structs of 1, 2, 4 or 8 bytes travel to C as a number and all others by their address, as Clang does it for `x86_64-pc-windows-msvc`.

### Programs with a window

A program that uses `web/page` (§9) becomes a program for Windows without a change. `web/page_windows` is then the other side: a window, OpenGL 3.3, sound,
keys, the mouse, gamepads, and kept data in `%APPDATA%`. F11, or Alt and Enter, makes it as large as the screen.

```sh
python3 web/make.py --windows --opc compiler/target/release/opc web/waves waves.exe
```

`page.HAS_WINDOW` says where a program is, `page.close()` ends it, and `page.fill_screen` does what F11 does. `opc.live` works there too.

### What is not there

- `std.net`: every call fails, because Windows has sockets of its own kind.
- Cranelift, `--debug` and assembly files. ARM.
- Unwinding: a debugger does not see which function has called which.
- A signature, so Windows warns about a program that comes from the internet.

`compiler/crates/opoka-driver/tests/windows.rs` runs the examples, `tests/run` and `tests/hosted` in Wine, as they are and optimised, compares values with Clang's code, and
opens a window. Wine is not Windows: what has been seen on Windows itself stands in `PROJECT_STATUS.md`.

## 11. An error in QEMU

`tests/native/threads.op` has a test for sequentially consistent accesses: two threads each store to one place and read the
other one, and at least one of them must see the other's store. In `qemu-aarch64` 8.2.2 this fails for code that LLVM
has made. It is not the compiler: the same program in C fails there too, compiled by GCC and by Clang, in 4,185 to 11,142
of 20,000 rounds. On x86-64 processors, a store can wait behind a later load, and QEMU does not prevent that for the
instructions `stlr` and `ldar`. The test accepts this one failure in the emulator and nowhere else.
