# Performance: Opoka next to C, C++, Rust and Zig

What phase 12 measured, with what, and what followed from it. Every number can be repeated with `benchmarks/compare.py`; the raw
data is in `benchmarks/results`. The larger tables are in [benchmarks/README.md](../benchmarks/README.md).

**In short** (2026-12-27, one shared cloud machine with 2 processors):

| | Result |
|---|---|
| Speed of programs | With all its checks, Opoka is as fast as Rust (1.00) and faster than the C and C++ programs (1.05 to 1.18) over 17 programs. On the 13 kernels alone, where only the compiler counts, it is within 5 % of Clang, GCC, Rust and Zig, except that G++ is 10 % faster |
| Memory of programs | As C; less than the others, whose runtimes begin with more |
| Size | 14 KB for "Hello", as C; Rust 343, Zig 459 |
| Start | 0.9 ms, as C; Rust and Zig 1.1, C++ 1.5 |
| Compiling, optimised | 6.2 s for 32,000 lines. Rust 6.5, C 5.8 to 6.9, C++ 7.2, Zig 134 |
| Compiling, quick | 1.3 s. C 0.5 to 1.3, Zig 0.9, Rust 1.7, C++ 2.7 |
| After a small change | **Slower than C and Rust**: 1.5 s optimised, where C needs 0.6 to 0.7 and Rust 0.8; 0.7 s quick, where C needs 0.1 and Rust 0.4 |

## 1. What is compared, and how it is fair

- **Programs.** 13 kernels (`benchmarks/kernels`) do the same work in the same way in each language, so they show what a compiler
  makes of it. Four programs (`benchmarks/library`) use what each language comes with, as somebody would write them: counting words
  with a hash map, sorting, writing two million lines, two threads. They show the library as much as the compiler. C has no hash map
  and is left out there; its `qsort` calls a function for each comparison, which costs it half of its speed in `order`.
- **The same machine for all.** Zig would take every instruction of the processor that it runs on, and the others the oldest x86-64.
  All get the oldest. All use the memory allocator of the same C library.
- **Checks.** Opoka checks every index and every overflow. So does Zig with `ReleaseSafe`, and Rust checks overflow if one asks for
  it. C and C++ check nothing. Both forms of Rust and Zig are measured.
- **Results are compared.** A program that says something else than the others stops the measurement.
- **Times** are medians of 7 runs, taken in turn, so that a slow minute hits everybody. Half of the programs varied by more than 15 %
  between their fastest and their slowest run on this shared machine: differences of 5 % mean little for one program, and more for the mean.
  A launcher in C starts the programs, because one in Python would count its own memory.
- **Compilers.** GCC 13.3, Clang 18.1.3, Rust 1.97 (LLVM 22), Zig 0.17.1. Opoka used the Clang 18 of the system. With the Clang 22 that Zig brings, its
  programs take 1.07 times as long, so the older one is no disadvantage.
- **Large programs** are written by `benchmarks/generate.py`, the same in each language: functions with a loop, a branch and a
  struct, in short chains of calls, a hundred in a file. No generated program is like a real one. This one has no generic code, which is where C++
  and Rust spend much of their time in practice.

Mistakes in the measuring that were found on the way, because numbers looked odd: a tool that gave two programs the same name, so that the column
of C with Clang showed C++; a `-lm` that made C start slower; a generated program of which only Opoka noticed that nearly
nothing of it ever ran; one that was a single chain of calls, as nobody writes it.

## 2. Speed of programs

Times relative to Opoka (`opc build --release`): 1.10 means that the other one takes 10 % longer. Geometric means.

| | 13 kernels | 4 with the library | All |
|---|---:|---:|---:|
| **Opoka** | 1.00 | 1.00 | 1.00 |
| C, `gcc -O2` | 0.99 | 1.96 | 1.13 |
| C, `gcc -O3` | 0.95 | 1.96 | 1.10 |
| C, `clang -O3` | 1.04 | 2.00 | 1.18 |
| C++, `g++ -O3` | 0.91 | 1.69 | 1.05 |
| C++, `clang++ -O3` | 0.96 | 1.61 | 1.09 |
| Rust | 0.95 | 1.16 | 1.00 |
| Rust, with overflow checks | 1.02 | 1.16 | 1.05 |
| Zig, `ReleaseFast` | 0.96 | 1.20 | 1.02 |
| Zig, `ReleaseSafe` | 1.11 | 1.39 | 1.17 |
| Opoka with Cranelift | 1.30 | 1.92 | 1.43 |
| Opoka without `--release` | 2.56 | 5.00 | 3.00 |

**Where Opoka is slower**, and why:

| Program | Opoka | Best | Why |
|---|---:|---:|---|
| `calls` | 717 ms | GCC 357 | GCC puts a recursive function into itself many times, LLVM never. Everybody who uses LLVM is at 640 to 1,150 |
| `shapes` | 904 ms | Rust 494 | As many instructions as in Rust, and as many wrong guesses. But LLVM keeps the sum in memory during the calls, and here it goes there and back twice in each round, in Rust once. C with Clang (919) and Zig (892) have the same. With Cranelift, Opoka takes 568 |
| `numbers` | 547 ms | Clang 404 | A check of an overflow in a loop that cannot be foreseen. Rust with that check takes 729, Zig 612 |
| `text` | 147 ms | C++ 64 | `std::to_chars` in C++ knows nothing of width and form, and writes directly into the array. Opoka, Rust and Zig go through their formatting |
| `matrix` | 159 ms | G++ 127 | GCC makes better vectors here; Rust is at 159, Clang at 165 |

## 3. What was found and made better

The comparison was worth more for what it showed than for its numbers. All of this was measured before and after:

| What | Before | After | The cause |
|---|---:|---:|---|
| Writing two million lines | 309 ms | 63 | Each number was measured in characters for a width that nobody had asked for; pieces were added byte by byte; there was no buffered standard output at all |
| Numbers to text and back (`text`) | 473 ms | 147 | The same |
| Counting words | 603 ms | 227 | A search for a space decoded UTF-8, at 50 instructions for each byte. Texts were compared and hashed byte by byte |
| Sorting three million numbers | 226 ms | 107 | Merging with a branch that nobody can foresee: 12.1 million wrong guesses, Rust 3.8 |
| Sorting a million records | 101 ms | 53 | The same, and LLVM made a branch again of a choice that had none |
| Sorting what stands in the opposite order | 133 ms | 5 | Nobody looked |
| Memory of a list that grows | twice that of C | as C | Always new memory and a copy, never `realloc` |
| Compiling 1,000 functions with `--release` | 72 s | 4.8 | LLVM's unroller is quadratic in the loops of a function, and LLVM puts every private function with one caller into it. Large programs now go to LLVM in parts that see each other's names |
| Our own optimiser on them | 8.9 s | 1.9 | It runs on all processors; searches for proofs against constants, 85 % of all, succeeded once in 286,000 times and are short now |
| The same build again | 72 s | 0.2 | Nothing of `--release` was kept |

Two mistakes in the compiler came to light as well: a borrow that ends soon could be stored behind a `static` value (MEM-24), which made
safe code unsafe, and a method called on such a value directly crashed the ownership check.

Zig runs into LLVM's quadratic loop too: that is why it takes 134 s for the large program. It is a property of this program's
shape, with many loops, and says little about Zig elsewhere: with 1,000 functions of the same kind in another arrangement it was at 13 s.

## 4. The compiler

2,000 functions in 20 files, 32,000 lines, medians of 3 runs, in seconds:

| Optimised | Everything | On one processor | One number changed | Nothing changed | Most memory |
|---|---:|---:|---:|---:|---:|
| **Opoka** | 6.2 | 11.4 | 1.5 | 0.16 | 296 MB |
| Opoka with Cranelift | 3.4 | 5.9 | 0.90 | 0.15 | 297 |
| C, `gcc -O2` | 5.8 | 11.6 | 0.60 | 0.00 | 40 |
| C, `clang -O3` | 6.9 | 13.7 | 0.71 | 0.00 | 96 |
| C++, `g++ -O2` | 7.2 | 14.1 | 0.74 | 0.00 | 77 |
| Rust | 6.5 | 11.6 | 0.77 | 0.34 | 414 |
| Zig, `ReleaseFast` | 134 | 133 | 135 | 135 | 1,307 |

| Quick | Everything | On one processor | One number changed | Nothing changed | Most memory |
|---|---:|---:|---:|---:|---:|
| **Opoka** | 1.3 | 1.7 | 0.73 | 0.16 | 258 MB |
| C, `gcc -O0` | 1.3 | 2.4 | 0.14 | 0.00 | 28 |
| C, `clang -O0` | 0.53 | 0.95 | 0.08 | 0.00 | 83 |
| C++, `g++ -O0` | 2.7 | 5.1 | 0.29 | 0.00 | 74 |
| Rust | 1.7 | 1.8 | 0.41 | 0.36 | 264 |
| Zig | 0.92 | 1.2 | 0.87 | 0.88 | 148 |

| Only checking | Everything | One number changed | Most memory |
|---|---:|---:|---:|
| **Opoka** | 0.45 | 0.22 | 143 MB |
| C, `gcc -fsyntax-only` | 0.17 | 0.17 | 13 |
| C++, `g++ -fsyntax-only` | 1.8 | 1.8 | 68 |
| Rust, `--emit=metadata` | 1.1 | 0.27 | 225 |
| Zig, `-fno-emit-bin` | 0.48 | 0.43 | 107 |

C and C++ are built by `make`, each file for itself; the others see the whole program. Zig can build faster after a change while it
stays in memory (`--watch`), which was not measured.

- **Several processors:** two make Opoka 1.8 times as fast with `--release`, and 1.3 times without. Checking and lowering run on one.
- **After a change**, `--release` took 5.4 s at first. Since each function's optimised form is kept by what went into it (TD-177), and since the compiler has another
  allocator and a cheaper hash (TD-180), it takes 1.5. Checking and lowering go over the whole program on one processor, which is the next thing to do for the speed
  of the compiler. A function that many others call takes longer, because all that can reach it are optimised again.
- All but Zig were measured again after that, on the same day. The machine was about 15 % faster then, so Zig's rows look a little worse than they are.
- **Memory:** more than C, because everything is one program; less than Rust.

## 5. The code itself

How many instructions the programs execute does not depend on what else the machine does. Geometric means over all 17, against Opoka:

| Opoka | Zig, `ReleaseFast` | Rust | Rust, with checks | C, `gcc -O2` | C, `clang -O3` | Zig, `ReleaseSafe` |
|---:|---:|---:|---:|---:|---:|---:|
| 1.00 | 1.00 | 1.03 | 1.09 | 1.12 | 1.15 | 1.23 |

So the checks that stay cost few instructions, because most are proved away or stand before a loop. `sieve` is where more of them stay than should: 696 million instructions, and 436 with GCC.

What optimising is worth, as instructions without it for each one with it: Opoka 4.3, C with GCC 2.0, Rust 5.7. Opoka and Rust lean on their optimisers, because their
libraries consist of small functions. A program in Opoka that is not optimised executes 1.9 times as many instructions as one in C with `-O0`, and 0.74 times as many as one in Rust.

## 6. Against the goals

[DESIGN_PHILOSOPHY.md](DESIGN_PHILOSOPHY.md), §8, set these before anything was built:

| Goal | Measured |
|---|---|
| Programs within 5 % of C and Rust | Reached on average, with LLVM: 1.04 against Clang and 0.95 against GCC and Rust on the kernels; better with the library. Single programs are up to twice as slow or as fast |
| The same bytes from every build | Yes: with and without what earlier builds have kept, on one processor and on two (`opoka-driver/tests/commands.rs`) |
| Checking again after one change in less than 50 ms | **Not reached** from the command line: 0.36 s for 32,000 lines, most of it reading and arranging what has not changed |

## 7. To repeat it

```sh
pip install ziglang            # if there is no zig
python3 benchmarks/compare.py start                     # a minute
python3 benchmarks/compare.py speed                     # 15 minutes
python3 benchmarks/compare.py compile --functions 2000  # 40 minutes
python3 benchmarks/compare.py count                     # 40 minutes, needs valgrind
python3 benchmarks/compare.py show                      # the tables again
```
