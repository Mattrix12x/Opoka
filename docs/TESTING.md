# Testing and verification

How Opoka is tested, what the campaigns of phase 11 found, what is proved, and what is not. Numbers are of 2026-12-26
unless something else is said.

## 1. The layers

| What | How | Where |
|---|---|---|
| Lexer, parser, canonical form | two implementations that agree, laws for random trees, damaged texts | `opoka-syntax/tests` |
| Types, effects, ownership | a verdict for each example of the specification; a program for each code and for messages that are easily missed | `opoka-query/tests` |
| Each feature of the language | §2 | `opoka-query/tests/features.rs` |
| MIR and LIR | verifiers in every build; every kind of damage to them is found | `opoka-query/tests/graphs.rs`, `opoka-lower/tests` |
| Code, ABI, optimiser | the same results in the interpreter, as plain machine code, and optimised by two backends, on two kinds of processors | `opoka-driver/tests` |
| Threads and tasks | many orders in the interpreter, and mistakes that it has to find | `tests/races` |
| Second opinions | Rust, C, C++, Python, zlib, OpenSSL and others on random inputs | `tests/tools` |
| Commands | each command of `opc`, also when it is called in a wrong way | `opoka-driver/tests/commands.rs`, `cli.rs`, `tools.rs` |

`cargo test --release` in `compiler/` runs all that needs no other compiler than the ones that it finds, in about 15 minutes on two processors. The tools in
`tests/tools` take a number of rounds and a seed.

## 2. Every feature has a test

`features.rs` reads the table of node kinds, which says what a program can be made of, and wants each kind, each word (such as each operator), each flag, each option
both used and left out, each list both empty and with several, and each kind of item at each of its places, in a program that **runs and checks its own results**. What
no program can have is in a list with the reason. `codes.rs` reads the codes out of the compiler's sources and wants a program for each. So a new feature without
a test, or a new code without one, fails the suite.

When the first of these was new, 90 of the features were in no program that ran. The programs written for them are `tests/run/rare.op` and `unreached.op`. They found
the mistakes marked with † in §6.

## 3. Coverage

    cargo install llvm_profparser --version 0.16.1
    python3 tests/tools/coverage.py
    python3 tests/tools/coverage.py --again --missing opoka-own

| Crate | Lines reached | of | |
|---|---|---|---|
| `opoka-asm` | 561 | 564 | 99.5 % |
| `opoka-bind` | 1528 | 1575 | 97.0 % |
| `opoka-codegen-cranelift` | 1088 | 1131 | 96.2 % |
| `opoka-codegen-llvm` | 806 | 822 | 98.1 % |
| `opoka-diag` | 286 | 292 | 97.9 % |
| `opoka-doc` | 414 | 424 | 97.6 % |
| `opoka-driver` | 2039 | 2130 | 95.7 % |
| `opoka-interp` | 2464 | 2590 | 95.1 % |
| `opoka-library` | 214 | 226 | 94.7 % |
| `opoka-link` | 233 | 244 | 95.5 % |
| `opoka-lint` | 765 | 830 | 92.2 % |
| `opoka-lir` | 3140 | 3199 | 98.2 % |
| `opoka-lower` | 1940 | 2013 | 96.4 % |
| `opoka-lsp` | 925 | 1029 | 89.9 % |
| `opoka-mir` | 5217 | 5405 | 96.5 % |
| `opoka-opt` | 4068 | 4167 | 97.6 % |
| `opoka-own` | 2131 | 2169 | 98.2 % |
| `opoka-package` | 931 | 991 | 93.9 % |
| `opoka-protocol` | 915 | 972 | 94.1 % |
| `opoka-query` | 257 | 262 | 98.1 % |
| `opoka-syntax` | 7822 | 8011 | 97.6 % |
| `opoka-target` | 152 | 159 | 95.6 % |
| `opoka-tree` | 859 | 904 | 95.0 % |
| `opoka-types` | 8037 | 8385 | 95.8 % |
| **all** | 46792 | 48494 | 96.5 % |

Before phase 11 looked at it, it was 95.5 %.

What is left are mostly answers to mistakes of the compiler itself ("a pair was expected"), machines and tools that are not there, and errors of the
operating system. A line that is reached is not a line that is right, so coverage is only used to find what nobody has tried.

## 4. Programs at random

**From what can be written** (`tests/tools`): `programs.py` writes whole programs in Opoka and in Rust: structs, enums, options, lists, boxes, closures,
iterators, failures, loops with names, patterns with guards, traits and objects. Each result, and each trap, has to be the same in Rust and in the four ways to run Opoka.
`borrows.py` compares which functions are refused, `behaviour.py` what small functions do, also when they pause. None of them writes `static` for a parameter, and that
is where the next hole was: phase 12 found it by chance (TD-176). `small_scope.rs` has a second set of statements for such values since then: all 250,047
functions of three of its first 63 statements were tried, 30,274 were accepted, and none does anything undefined. With the rule of TD-176 switched off, it finds the hole at once.

**From what exists** (`compiler/fuzz`): a fuzzer guided by coverage. Its first target changes the tests as *trees*, not as bytes: it takes nodes of one program into another,
repeats, removes and swaps them, and changes names, numbers and operators. So most of what it makes gets as far as the checks of types and ownership, where a change of
bytes nearly always ends in the parser. An oracle then asks:

- does the printed form parse to the same tree;
- does no message say that the compiler has made a mistake, and are all places and fixes inside of the text;
- does an accepted program without `unsafe` never do anything undefined in the interpreter, which notices uses after the end, reads of what nobody wrote, wrong
  addresses, overflows of the stack and races;
- do the graph, LIR and optimised LIR give the same results?

The other targets read damaged LIR as text, and give damaged messages, manifests and comments to the protocol, the package manager and the documentation.

    compiler/fuzz/run.sh source -max_total_time=3600
    /tmp/opoka-fuzz/build/x86_64-unknown-linux-gnu/release/corpus --reduce /tmp/opoka-fuzz/found/crash-..

It needs no nightly compiler: the passes for coverage are in the one that everybody has.

## 5. What is proved

Tests show that something is right for what was tried. For some parts of the compiler, more is possible:

| Part | What is shown | How |
|---|---|---|
| Rewrite rules of the optimiser | each of the 172 rules, for all numbers and for 8 to 128 bits | Z3, when a rule is added; the proofs are on record (TD-079) |
| Bounds of numbers, by which checks are removed | 44 rules of `ranges.rs`, for all bounds and all numbers of 8 to 128 bits: 223 proofs | `tests/proofs/ranges.py` with Z3, 5 minutes |
| Ownership | every function of up to three statements out of 50 that own, lend, move, swap, loop, defer, capture and destroy: 127,550 functions, of which 80,759 are accepted, and none does anything undefined, for every way that its conditions can go | `opoka-query/tests/small_scope.rs`; `LENGTH=3` |
| What is accepted, against Rust | all functions with up to three arguments of 26 to 35 kinds, 1,000 statements, and sequences of up to six statements about borrows in structs, options, enums, lists and closures: every difference has a reason. This found a hole and a rule that was too strict (TD-179) | `tests/tools/short.py` |
| Functions in circles | 700 random programs, run in four ways and compared with Rust: no difference | `tests/tools/circles.py` |
| Kept results of the optimiser | 1,600 random changes of the test programs, in 15 ways, and 6,000 small programs with functions in circles, each compared with a build from nothing: no difference. Five parts of the key were left out, one at a time, and a test failed each time | `opoka-opt/tests/kept.rs`; `SEED`, `ROUNDS`, `CIRCLES` |

**The bounds.** `ranges.py` has the formulas of `ranges.rs` once more, in a form that works on numbers and on terms of the solver. That they are the same
is tested: the compiler writes down 449,793 of its answers, and all are equal. A product that wraps around is proved up to 32 bits by itself, and for more by
its parts: it is the meeting of two bounds whose rules are proved for all widths. Rules made wrong on purpose are refuted with an example.

**What was looked at and not done:**

- *A proof of the ownership rules.* RustBelt and Oxide did this for a part of Rust, and it took years. A model of Opoka's rules in Lean or Rocq would be a project of its
  own. It would pay when the rules stand still; the last change was on 2026-12-25. Until then, small functions without exception, and comparison with Rust, are the evidence.
- *Checking each compilation* (translation validation, as Alive2 does for LLVM): compare LIR before and after the optimiser with a solver, for every function. The
  interpreter of LIR is a precise meaning to start from. Memory and loops make it hard. It is the most promising next step, because it would cover
  passes that are written in Rust and not as rules.
- *Kani*, which proves things about Rust code itself, would make the copy of the formulas needless. It could not be installed here.
- *Proved code generation*, as in CompCert: Cranelift and LLVM are outside of this project. Self-hosting (phase 13) will not change that.

## 6. What the campaigns found

| Campaign | Size | Result |
|---|---|---|
| Programs as trees (`source`) | the last round had two runs of 90 minutes and 180,000 programs; more than 300,000 in all | the first two below while it was built, then three crashes and an endless compilation, all corrected |
| LIR as text (`lir`) | 15 minutes, 6.8 million texts | nothing |
| Protocol, manifests, comments (`outside`) | 15 minutes, 18,719 messages and files | nothing |
| Whole programs with a twin in Rust | 630 programs, 7,560 cases, four ways to run them | no difference in results or traps; four programs that should have been accepted at first |
| What is refused, against Rust | 24,000 random functions | none that only Rust refuses without a known reason; 11 with nested borrows that only Opoka refuses |

What was wrong, and is corrected, each with a test:

- **A name that nothing declares passed without a word** at the start of a path, as in `itmes.len()` or `io.println` without its import, inside of closures and beside other errors. This is
  the worst that phase 11 found: a model that misspells a name would not have heard about it until later.
- **A right program that ended the compiler:** a trait with a method that takes an object of its own trait, as `fn beats(&self, other: &dyn Beast)`. No program written by hand
  had one.
- **Circles were followed until the stack was full:** a struct that contains itself, in most places where its size matters; `type A = A;`; constants in types that need each
  other. A trait that is its own supertrait was accepted. `circles.txt` has 50 kinds of circles, and `tests/tools/endless.py` asks 1,620 questions about types that contain themselves.
- **The time to check doubled with each level** of calls inside of each other with type arguments, as in `iter.once(iter.once(x).sum[u32]()).sum[u32]()`: 20 seconds for 16
  levels, and 0.1 now.
- Three crashes of the checker on wrong programs: an impl for a type that does not exist, a constant of a trait that is called like a function, and `fail` in a closure
  that declares no error. Now each gets its message, and any crash says that the compiler is at fault.
- **A compilation that never ended**: a function that calls itself with a larger type each time, as `f[T]` that calls `f[(T, T)]`. It is refused now (TYP-36).
- Two overflows in the lints, for shifts by negative constants and for unsigned numbers of 127 bits.
- † Arguments of types were not held against bounds and kinds: `Vec[u8, u8]`, `Holds[u8]` for an effect.
- † When a type implemented a generic trait more than once, a call took the first implementation. Implementations with a parameter for a number or an effect were not found.
- † A parameter of an impl that nothing determines was accepted.
- † The hint for a constant with borrows led to another error.
- `@derive(Default)` on an enum without payloads was accepted, and did nothing.
- A count of a shift took the type of the number that is shifted, when it was a call. `&(c ? a : b)` did not fit `&dyn Tr`.
- A wrong command of `opc` printed the whole usage, and not what was wrong.

No campaign found wrong machine code, a wrong result of the optimiser, or anything undefined in an accepted program. (Later, small programs whose functions call each other in circles, made for another
purpose, found one that the optimiser never finished: TD-177.) How often something new was found is what matters most: after 20 minutes at first, and in the last round once, in three hours of
computing: a loop over something that is no list, in a function that a constant needs, a crash on a wrong program that is corrected, too. So longer runs will still find something, but rarely.

A fuzzer can miss what it finds: with `-fork`, a program that fills the stack ends without a file and without a message. Three of these were only a number in the log at first. `FUZZ_NOW=file`
keeps what was tried last.

## 7. Mistakes made on purpose

Tests can also be tested. `cargo mutants` makes small mistakes in the compiler, one at a time, and runs the tests. For every sixth place in the ownership checker (147 mistakes, 121
of them programs that Rust accepts), four of the suites noticed 87. The 34 others were looked at:

- Two would have accepted programs with uses after the end: what an element of an array, or the content of a box, borrows was not tested. It is now, in small functions and in cases of their own.
- Four are about values whose end looks at what they borrow, in tuples, arrays, closures and generic functions. The checker was right, and nothing tested it. There are cases for each now.
- Two are about constants that move something out of a static. There are cases now.
- One more is noticed by the comparison with Rust.
- The other 25 were not noticed by 4,200 random functions compared with Rust either. Most make the checker coarser, or change nothing that anybody can see: mostly in what a call
  with open types may store. For some it is not known whether a program exists that would show them.

    cargo install cargo-mutants
    cargo mutants -p opoka-own --shard 0/6 --profile release -- -p opoka-query --test ownership --test verdicts --test codes --test small_scope

## 8. The compiler in Opoka as a test

The compiler that is translated to Opoka (`selfhost`) is the largest program there is, and its output has to be the same as that of the
one in Rust, byte for byte ([SELFHOSTING.md](SELFHOSTING.md)). It found five mistakes that nothing else had found (CHANGELOG, 2026-12-27).

After the rules for static data and for stores had changed (TD-184), the campaigns ran again on 2026-12-27:

| What | Result |
|---|---|
| All 21,931 programs that the fuzzer had kept, and 94,241 runs from the new tests in 40 minutes | nothing found |
| 4,400 random functions, compared with Rust's borrow checker | none that only Rust refuses; 6 that only Opoka refuses. One looked like a hole at first, but the tool had not written out that a field lends |
| 60 random programs (720 cases) and 40 with functions in circles | no difference |

## 9. What this does not show

- ARM has been seen only in an emulator, and programs for Windows are tested in Wine, which is not Windows.
- The interpreter knows no assembly and few functions of the system, so programs with them are not watched for what is undefined.
- Programs at random have no `unsafe` code, and use a small part of the library. Threads are tested with programs written by hand.
- Whoever wrote the compiler wrote the tests. Second opinions from other compilers and libraries are there because of that.
