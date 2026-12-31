# The compiler in Opoka

`selfhost/` is a compiler for Opoka, written in Opoka. It compiles itself. The decision and the evidence are in
TD-183 ([TECHNICAL_DECISIONS.md](TECHNICAL_DECISIONS.md)).

## 1. What is where

| Place | What it is |
|---|---|
| `compiler/crates` | The compiler in Rust: the source of everything, the reference, and the way back |
| `compiler/port` | The tool that writes Opoka from these sources; `by-hand/` has the functions that it does not translate |
| `selfhost/src` | One module for each crate, generated, and `support.op`, `main.op` and `live.op`, written by hand |
| `selfhost/data` | What the compiler carries in itself: the tables of the grammar, the texts of messages, the library |
| `selfhost/bootstrap.sh` | Lets the compiler compile itself, and compares the stages |
| `compiler/port/compare` | Compares both compilers |

Nobody edits the generated modules. A change is made in Rust, tested there, and translated:

    compiler/port/translate.sh RUST_LIBRARY

`RUST_LIBRARY` is the directory `library` of the sources of Rust 1.97.0. The tool reads it to know the types of what the
compiler uses. Building the Opoka compiler does not need it, and neither does the bootstrap.

## 2. Use it

    cd selfhost
    ../compiler/target/release/opc build --release --backend llvm -o /tmp/opc1 .
    /tmp/opc1 emit --check NAME=FILE.op         problems, in the same words as `opc check`
    /tmp/opc1 emit --mir NAME=FILE.op           MIR; without `--mir`, LIR
    /tmp/opc1 emit -O --llvm NAME=FILE.op       LLVM's text, optimised by Opoka's own optimiser
    /tmp/opc1 emit -O --llvm --package NAME DIRECTORY

`--target aarch64-linux` makes code for ARM, and `--tests` adds the tests. Clang makes a program of the text, as `bootstrap.sh` shows.

## 3. The bootstrap

    selfhost/bootstrap.sh [DIRECTORY]

Stage 0 is the compiler in Rust, and makes stage 1. Stage 1 makes stage 2 of the same sources, and stage 2 makes stage 3. The script
stops if any of these are not equal: the LLVM text of all three stages, and the programs of stages 2 and 3. It takes 14 to 16 minutes.
The text is also the same if the package is in another directory.

Since stage 1 was made by a compiler in another language and writes what that one writes, the diverse double-compile that TD-025 asks
for agrees too. Both compilers have the same author and one is translated from the other, so a mistake in the source is in both. The
comparison finds mistakes in how Opoka code is compiled, not mistakes in what the compiler was meant to do. Clang is the same for all stages.

## 4. How it is compared

| What | How | Result (2026-12-27) |
|---|---|---|
| Five stages (MIR, LIR, LLVM; the last two also optimised) of 76 programs | `compare/stages.sh OPC` | 380 of 380 equal |
| Messages for 322 wrong programs of the tests | `compare/messages.py 1` | all equal |
| Messages for 1,200 programs with random damage | `compare/damaged.py 400 SEED` | all equal |
| Syntax trees of 2,337 files | `compare/reference.rs` | all equal |
| Code for ARM, and a compiler that runs on ARM in QEMU | `--target aarch64-linux` | equal |

`cargo test -p opoka-driver --test selfhost` compares three programs and the messages of a wrong one each time that the tests run, and
checks that `selfhost/data` has the same library as `stdlib`.

## 5. Speed

One run each, on the package of the compiler itself (78,887 lines), one thread, without a cache:

| | in Rust | in Opoka |
|---|---:|---:|
| Check | 8.2 s, 394 MB | 12.8 s, 416 MB |
| Optimise and write LLVM's text | 89.6 s, 1,048 MB | 123.4 s, 1,073 MB |

So the same compiler takes 1.4 to 1.6 times as long in Opoka. It is not known yet where the difference comes from.
