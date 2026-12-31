# How mature Opoka is

The review that ends the directive's 14 phases (2026-12-28). It answers one question: **can serious systems development be built on Opoka now?** What
is said here was run or tried again for this review, unless a date says otherwise.

**The answer in short.** For experiments, and for programs of your own on Linux and x86-64 that agents write and tests watch: yes. For
production, for anything that has to be secure, for other people's programs, or as the ground of an operating system: not yet.
The language is complete enough, and it is fast. What is missing is mostly not code: nobody but its author has used it for a
real program, it has run on one kind of real processor, and its safety is tested and not proved.

## 1. The thirteen questions

*Ready*: nothing known stands in the way. *Usable*: it works, and the limits are known. *Not ready*: do not rely on it.

| Question | State | Why |
|---|---|---|
| Language specification | **Usable** | 369 rules, each with evidence. The rules for types and ownership are prose. Those for aliasing in unsafe code are precise and checked by the interpreter since TD-188 |
| Stability of the compiler | **Usable** | 55,259 new programs of the fuzzer, and all 21,931 that it had kept on 2026-12-27, crash nothing. But this review alone found about twenty mistakes, so there are more |
| Type system | **Usable** | Compared with Rust and with itself, not proved. The review found a wrong type for a literal, and an assignment that found its place twice |
| Memory safety of safe code | **Usable** | Every small function tried, and random ones compared with Rust. The last holes were found on 2026-12-26 and 2026-12-27 (TD-176, TD-179). There is no proof |
| Memory safety of unsafe code | **Usable** | The interpreter notices most kinds of undefined behaviour since this review. Two borrows that must not exist at once are not among them |
| Stability of the ABI | **C: ready. Opoka's own: none, on purpose** | Layouts and calls are those of GCC and Clang (99 random types and 375 signatures, 120 types from headers: no difference). Between Opoka modules of two compiler versions nothing is promised (MEM-32) |
| Backends | **Usable** | LLVM and Cranelift give the same results in every test, on x86-64 and on an emulated ARM. No ARM hardware has been used |
| Standard library | **Usable** | All 20 topics of the directive are there. No TLS and HTTP; the cryptography has not been reviewed by anybody else |
| Tools | **Usable** | Formatter, lints, packages, tests, measurements, documentation and a language server, in one program. The language server has never met a real editor, and there is no central place for packages |
| Platforms | **Not ready** | Linux on x86-64 is good. ARM is emulated only. Programs for Windows are made since 2026-12-31 and tested in Wine. macOS has never been tried |
| Documentation | **Ready** | A guide that teaches agents the language, whose programs are tests; specification, decisions with reasons, limits. All links and all files that it names are there |
| Speed | **Ready** | As fast as Rust and C over 17 programs, with all checks (2026-12-27). Building again after a small change takes twice as long as in Rust |
| Tests | **Usable** | 96.5 % of the compiler's lines are reached, and random programs are compared with Rust, GCC and Clang. All of it was written by the author of the compiler, and the parts that this review found broken were covered too |
| Bootstrap | **Ready** | The compiler compiles itself, three stages equal bit for bit. The source is still the one in Rust, on purpose |

## 2. What the review found

It did not go through a list of features. It took every promise that the project makes and asked for the test that shows it. This is what was not true, and is
true now, with a test for each:

| Promise | What was so |
|---|---|
| "The interpreter notices undefined behaviour" (UNS-10) | It did not notice memory that nobody had written, a `bool` that was 3, a `char` that was none, wrong alignment, an access just behind a variable, a pointer or view that was too long |
| "Each fix that is graded `auto` is certain" (TD-052) | Nine kinds of advice could go in a circle or break the program. One of them hit a common program: two `let Port(state: state)` in one function |
| `Simd[T, N]` (TYP-25) and `type_name[T]()` (CMP-9) | Did not exist |
| "A visible signature names nothing hidden, bounds included" (MOD-13) | Bounds and the traits that a trait builds on were not looked at |
| "Each effect at most once" (EFF-3), "holes are reported" (HOL-2) | The first was not checked, the second only by the protocol and not by `opc check` |
| `v[next()] += x` finds its place once | Twice, if the type of the number was a parameter. **This gave wrong results** |
| `c ? 1 : trap("x")` as an `i32` | The `1` became an `i64`, and the program was refused |
| "`opc fix` applies what is certain" | One fix that did not help took all others of its round with it |
| Every decision is in the index, every dependency has its reason, the limits are up to date | 50 decisions were missing, there was no list of dependencies, and three limits were out of date |

Two lessons. A test that names the rule that it is for costs nothing, and without the names nobody saw that 131 rules had none. And a claim that sounds
like a fact ("notices undefined behaviour") has to be tried with the thing that it is about, not with programs that are right.

## 3. Measured for this review

| What | Result (2026-12-28) |
|---|---|
| The whole suite, on x86-64 and on ARM in an emulator | 303 tests, all pass |
| The compiler compiles itself | stages 1, 2 and 3 equal bit for bit; the same output as the one in Rust for 80 programs in five stages, and the same messages for 322 wrong ones |
| Rules with evidence | 369 of 369: 298 named in tests, 71 in `specification/evidence.txt`, 6 of these with the reason why no test can show them |
| Lines of the compiler that tests reach | 46,792 of 48,494, 96.5 % |
| Fuzzer, 25 minutes from the new tests | 55,259 programs, nothing found |
| Functions compared with Rust's borrow checker | 2,000: none that only Rust refuses, one that only Opoka refuses |
| Whole random programs compared with Rust | 60, 720 cases: no difference |
| Layouts and calls compared with GCC and Clang | 99 types, 375 signatures; 120 types from random headers with 721 fields: no difference |
| Following the compiler's advice | 388 wrong programs of the tests and 900 strange ones: no circle, nothing broken |
| Undefined behaviour of 16 kinds | all noticed |
| Vectors against plain loops | a dot product 6.6 times as fast, a wrapping sum 4.3, the Mandelbrot set 2.3; checked sums and counting the same |

The comparison with other languages and the size of the compiler's memory are from 2026-12-27 ([PERFORMANCE.md](PERFORMANCE.md)).

## 4. The directive, phase by phase

Only what is missing or different is listed. Everything else that the directive names is there, and
[IMPLEMENTATION_STATUS.md](../IMPLEMENTATION_STATUS.md) says where its evidence is.

| Phase | Missing or different |
|---|---|
| 1 Research | — |
| 2 Design | No types of types (higher-kinded). No memory for each thread, no cancelling of tasks from outside. Regions are arenas in the library, not in the types |
| 3 Representation | No agent has used the protocol by itself: experiment E2 waits for a budget (decision of the maintainer) |
| 4 Compiler | — |
| 5 Intermediate representation | — |
| 6 Optimisation | Loops are not exchanged, nor data laid out again for caches. Vectors for loops, registers and the choice of instructions are LLVM's and Cranelift's |
| 7 Targets | RISC-V was tried with a patch and is not part of the compiler. WebAssembly has 64-bit addresses only, so it does not run in Safari. No 32-bit addresses. Programs for Windows have no sockets. No machine code on macOS |
| 8 Other languages | No `va_list`, no `long double`, no vectors as arguments, no headers of C++ |
| 9 Library | No TLS, HTTP, LZ4, large whole numbers; tasks do not wait for sockets by themselves |
| 10 Tools | One program instead of a directory `toolchain/`. Packages have no central place, workspaces or signatures |
| 11 Tests | The formal part is proofs of 172 rewrite rules and 44 rules about bounds. Neither types nor ownership are proved |
| 12 Speed | Slower than Rust after a small change |
| 13 Self-hosting | The compiler in Opoka is translated from Rust, and has only the parts that a compiler needs |
| 14 This review | — |

**Was the main goal reached?** The directive wants a language in which AI writes software precisely and reliably. The honest answer is that this is not known. Four free
chats wrote six programs each, by hand (round 5, 2026-12-27): of three of them 7 of 18 programs were right in Opoka after `opc fix`, and 8 of 18 in
Rust, which they know from training and Opoka from one page. A fresh Claude had 5 of 6 in both. That is encouraging and proves nothing. E2 would.

## 5. Before an operating system is built on it

The directive wants to know when the language can carry "serious downstream systems development". In this order:

1. **Real use.** One program of some thousand lines that somebody needs, written by agents and used for weeks. Everything so far that was used for real
   (the translated compiler, the answers of agents) found mistakes that no test had found.
2. **Real machines.** ARM hardware, and a PC that starts from it without a system. The emulator is known to be wrong in one place ([TARGETS.md](TARGETS.md), §11).
3. **The rules for aliasing** (UNS-6), written precisely and checked by the interpreter. A kernel is mostly unsafe code, and this was the
   one kind of mistake in it that nothing found. *Done on the same day: TD-188.*
4. **Closures that can be kept** in a list without a trait for each kind (`dyn Fn`). It is the most natural thing that Opoka refuses.
5. **A second pair of eyes** on ownership and on cryptography: a model in Lean or Rocq, or a person who knows such systems.
6. **A promise about versions.** Rules change almost every day. Before others build on it, a version has to stay.
7. **Machine code on Windows**. *Done on 2026-12-31: TD-194.*
8. **E2**, to know whether the reason for all of this holds.

Nothing on this list says that the design is wrong. The first two cost no new code at all.
