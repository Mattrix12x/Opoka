# Roadmap

The project began with a plan of 14 phases, which these documents call the directive. A phase is complete only when its exit
evidence exists in the repository.

| Phase | Scope | Status | Exit evidence |
|---|---|---|---|
| 1 | Research | **Complete** (2026-12-19) | `docs/` four documents; experiment E1 reproducible |
| 2 | Language design | **Complete** (2026-12-20, draft) | Machine-readable grammar proved LL(1); every example parses with two independent parsers; normative chapters for syntax, types, memory, effects, errors, concurrency, modules, compile time, unsafe/FFI, contracts |
| 3 | AI-native representation | **Complete** (2026-12-22) | OP-Tree, OP-Bin, OP-JSON with round-trip tests; AI Interaction Protocol conformance tests with a mock client. E2 and E3 are blocked by the maintainer's budget decision and are not part of this exit. |
| 4 | Compiler (Rust) | **Complete** (2026-12-22) | Real programs compile natively (Cranelift) and in the interpreter with matching output |
| 5 | Intermediate representation | **Complete** (2026-12-23) | MIR and LIR verifiers, tested with damaged programs; text forms that read back exactly; native code from LIR alone, with the same results as before |
| 6 | Optimisation | **Complete** (2026-12-23) | Every pass measured by leaving it out, and compared on random functions, all test programs and generated programs; rules proved; LLVM backend |
| 7 | Backends and targets | **Complete** (2026-12-23) | The same tests on x86-64 and ARM, with and without a system, in emulators; code for kernels. WebAssembly and RISC-V were tried and not added |
| 8 | FFI | **Complete** (2026-12-24) | Random types, signatures and headers compared with GCC and Clang on two processors; programs with seven C libraries, C++, Rust and Python |
| 9 | Standard library | **Complete** (2026-12-25) | Every part compared with another implementation; `core` and `alloc` run on machines without a system |
| 10 | Toolchain | **Complete** (2026-12-25) | Packages, lints, test runner, measurements, documentation, language server, SARIF and variables in debuggers, each with tests |
| 11 | Testing and verification | **Complete** (2026-12-26) | Coverage report and logged campaigns in `docs/TESTING.md`; each feature and each code has a test |
| 12 | Performance | **Complete** (2026-12-27) | Reproducible comparison against C, C++, Rust, Zig: `docs/PERFORMANCE.md`, `benchmarks/compare.py`, raw data in `benchmarks/results` |
| 13 | Self-hosting | **Complete** (2026-12-27) | Stage fixpoint and diverse double-compiling |
| 14 | Maturity review | **Complete** (2026-12-28) | [docs/MATURITY.md](docs/MATURITY.md); every rule has evidence, checked by `opspec.py` |

## Phase 2 work items

- [x] Grammar (`specification/grammar/opoka.ebnf`) and tooling (`specification/tools/opspec.py`):
  LL(1) with 0 conflicts; Lark also builds LALR(1) without conflicts
- [x] Examples: 9 valid, 35 invalid, 2 prefix (`specification/examples/`), all checked
- [x] Chapters 01–12: 301 rules and 63 executable examples, all parsed by both parsers
- [x] Decision log updated: TD-035 to TD-047 record the Phase 2 decisions, and the Phase 1
      records they supersede or refine carry update notes
- [x] E4 (ownership coverage on real systems code), done in Phase 3. E5 is no longer needed in its
      planned form (TD-037)

## Phase 3 work items

- [x] Representation specification: node kinds, NodePath and DeclPath, OP-JSON schema, OP-Bin
      format, hashing (`specification/representation/`, chapter 13)
- [x] Cargo workspace under `compiler/`, with the naming isolation of TD-048
- [x] Lexer in Rust, token-for-token equal to the reference lexer on every example
- [x] Parser in Rust, agreeing with the reference parser on every example, including diagnostics
- [x] OP-Tree, the canonical printer, and the round-trip laws of ARCHITECTURE §2.2 tested
- [x] OP-JSON and OP-Bin codecs, interface and body hashes, with round-trip tests
- [x] Edits addressed by DeclPath and NodePath, with plain-text envelopes (TD-055)
- [x] Diagnostics: one model and three renderings (human, JSON, compact text for models)
- [x] Recovery inside declarations, fixes that have been tried, and checks of form (TD-052, TD-054)
- [x] The AI Interaction Protocol server and `opc`, with a mock-client conformance suite (chapter 14)
- [x] E4: borrows in 27 `no_std` crates; `in *p` added because of it (TD-053)
- [ ] E2, E3: blocked (maintainer's decision, 2026-12-20)

What the directive asks for in Phase 3 and later phases provide: verifying type correctness came with
Phase 4, the intermediate representation with Phase 5, and its optimiser with Phase 6.

## Phase 4 work items

- [x] Names, visibility, types, traits, generics, effects, failures, holes (`opoka-types`)
- [x] MIR, layouts, destructors (`opoka-mir`); ownership and dependences (`opoka-own`)
- [x] Interpreter, constants, native code, debug information, linking
- [x] Incremental checking and building; reproducible builds
- [x] C calls in both directions; `core`, `alloc` and the first part of `std`
- [x] The protocol runs programs and tests and tells types (`run`, `test`, `type_of`)
- [x] Comparison with Rust on random programs (TD-067)
- [x] Fixes that follow from types, with a test for each kind (finished in Phase 5, TD-069)

## Phase 5 work items

- [x] LLVM IR, MLIR and representations of our own compared (TD-070)
- [x] MIR: a verifier (MIR-1 to MIR-7), and a text form that reads back
- [x] LIR: control flow, values, memory, calls, facts, effects, atomics, fences, volatile access, vectors,
      assembly; a verifier (LIR-1 to LIR-10), and a text form that `opc` also takes as input
- [x] Lowering from MIR to LIR, and `promote`, which makes values of what needs no memory (TD-071)
- [x] The Cranelift backend compiles LIR and nothing else; each operation is compared with Rust
- [x] Verifiers tested with damage of 29 kinds, and with 400,000 damaged texts (TD-072)
- [x] Facts for the optimiser, tested while programs run (TD-073), and effects worked out from the code (TD-078)
- [x] In the language: all operations of `Atomic` with their orders, fences, `Volatile`, assembly on x86-64
- [x] Limits instead of crashes for programs that are too large (TD-077)
- [x] Moved to Phase 9, and done there: tasks that wait. `await` needs executors, and without them nothing could test how
      waiting is represented

## Phase 6 work items

- [x] An interpreter for LIR and one definition of its arithmetic, as the reference for all optimisations
- [x] Rewrite rules as data, each proved by Z3 for all numbers of 8 to 128 bits (TD-079)
- [x] Passes: inlining, constants, common subexpressions, branches, code that is dead, known loads and stores,
      loops, checks that cannot fail, allocations that never leave (`docs/OPTIMISER.md`)
- [x] Summaries of what functions do to memory; calls through tables and pointers that become direct
- [x] LLVM as a second backend, by way of its text form (TD-085)
- [x] Decisions with a log and policies; `tune.py` as the interface for a model or a search (TD-084)
- [x] Profiles (TD-087)
- [x] 13 kernels in Opoka and C (`benchmarks/kernels`), and what each pass is worth
- [x] Every item of the directive's list looked at, with the result (`docs/OPTIMISER.md`, §10)
- [ ] Not done, with reasons in `docs/OPTIMISER.md`: exchanging loops and changing the layout of data for caches

## Phase 9 work items

The plan, with what each part holds, is `docs/LIBRARY.md`.

- [x] Lists of views, such as `Vec[str]`: rules, checker, library, comparison with Rust (TD-124)
- [x] Threads, locks and channels; an interpreter that tries many orders and finds races (TD-125, TD-127)
- [x] Tasks: functions that wait, as state machines, and an executor (TD-126, TD-128)
- [x] `Rc`, `Arc`, `VecDeque`, `Duration`; a guide for threads and tasks (`docs/THREADS.md`)
- [x] `HashMap`, sorting by a key, `collect`; modules read only when they are needed (TD-129 to TD-136)
- [x] Text: numbers from text, `lines`, `join`, `replace`
- [x] Files, paths, arguments, time (TD-137)
- [x] The other collections, `Weak`, channels for tasks (TD-138)
- [x] Mathematics and random numbers (TD-140)
- [x] `Encode` and `Decode`, `json`, `parse` (TD-142)
- [x] Unicode, hashes, `compress`, `crypto` (TD-146)
- [x] Sockets, the log, dates, allocators, helpers for tests and for debugging (TD-147 to TD-149)
- [x] Exit evidence: the table in `docs/LIBRARY.md`, §5
- [ ] The same programs in Opoka and in Rust, written by the same agents

## Phase 12 work items

The report is `docs/PERFORMANCE.md`.

- [x] The same programs in Opoka, C, C++, Rust and Zig: 13 kernels, four with the libraries, and large ones by a generator
- [x] Speed, memory, size, start, executed instructions (TD-172)
- [x] Time to compile: quick and optimised, on one processor and on all, after a change, and without one
- [x] Causes found and removed where Opoka was slowest: text, output, hash maps, sorting, growing lists, LLVM with large functions, our optimiser (TD-173 to TD-175)
- [x] The optimiser's results kept between builds: after a small change, `--release` takes 1.5 s instead of 5.4 (TD-177, TD-180)
- [x] Tests of the maintainership rules with `static` values, in all short functions (TD-176)
- [x] Fixes for imports that are missing know every public name of the library
- [ ] Checking and lowering on several processors

## Phase 11 work items

What was found, and how to repeat it, is in `docs/TESTING.md`.

- [x] Fuzzing guided by coverage: programs as trees, LIR as text, protocol, manifests and comments (TD-167)
- [x] Whole programs at random, compared with Rust in four ways to run them (TD-168)
- [x] A test for each feature of the language, each code and each command (TD-169)
- [x] Coverage of the compiler: 96.4 % of its lines
- [x] Proofs of the rules about bounds, by which checks are removed; every short function against the ownership rules (TD-170)
- [x] Mistakes made on purpose in the ownership checker
- [ ] Checking each compilation with a solver, and a mechanised model of ownership: looked at, and left for later (`docs/TESTING.md`, §5)

## Phase 10 work items

How to use it all is in `docs/TOOLS.md`.

- [x] Packages: manifest, versions, lock file, features, embedded files, promises about effects and unsafe code (TD-159 to TD-161)
- [x] Building without naming files: `new`, `add`, `remove`, `update`, `fetch`, `tree`, `audit`
- [x] Formatter (`opc fmt`, since Phase 3)
- [x] Lints and an analysis of values (`opc lint`, TD-163)
- [x] Test runner: filters, several at a time, time limits, JSON
- [x] Measurements: `@bench`, `std.bench`, comparison with an earlier run (TD-162)
- [x] Documentation: pages, JSON, text, examples that are tried (TD-164)
- [x] Language server (TD-165)
- [x] Problems with category, explanation and context; SARIF (PRO-24)
- [x] Variables and types for debuggers (TD-166)
- [x] Incremental: checks and machine code are kept by content (TD-065, since Phase 4)
- [ ] The language server in a real editor

## Phase 8 work items

- [x] Values travel to and from C by the rules of its compilers, on x86-64 and ARM (TD-107); layouts of all types that C knows
- [x] Variadic functions, function values and callbacks, strings, tables with pointers in them (TD-109, TD-110, TD-112, TD-113)
- [x] `opc bind`: declarations from headers, with a check of every layout against Clang (TD-111)
- [x] `opc header`: headers from exported functions (TD-116)
- [x] Libraries of the system on the command line (TD-114), and programs that use seven of them
- [x] C++, Rust, Python, and code that LLVM optimises together with C (TD-118)
- [x] Exit evidence: `tests/tools/abi.py` and `headers.py` compare random types, signatures and headers with GCC and Clang
- [ ] Not done, with reasons in `docs/FFI.md`, §9: `va_list`, `long double`, vectors, and headers of C++

## Phase 14: complete (2026-12-28), see docs/MATURITY.md

- [x] Each rule of the specification against the test that shows it, and tests from the text of the rules
- [x] Each claim about safety and about certain fixes tried with programs that are wrong
- [x] What was missing and could be mended in the review is mended (TD-185 to TD-187)
- [x] A report with a verdict on each of the 13 questions, and what has to come before others build on Opoka

## After the 14 phases

In the order of docs/MATURITY.md, §5:

- [ ] One real program, used for weeks
- [ ] ARM hardware, and a PC without a system
- [x] The aliasing rules of unsafe code, written precisely and checked by the interpreter (TD-188)
- [ ] `dyn Fn`: closures that can be kept
- [ ] A second opinion on ownership and cryptography
- [ ] A version of the language that stays
- [x] Machine code on Windows (TD-194)
- [ ] E2, when there is a budget

## Phase 13: complete (2026-12-27), see TD-183

- [x] A tool that writes the compiler in Opoka from the one in Rust (`compiler/port`), and its package (`selfhost`)
- [x] Every stage the same as in Rust, byte for byte: trees, messages, MIR, LIR and LLVM's text, optimised or not
- [x] The compiler compiles itself: stages 1, 2 and 3 are equal bit for bit (`selfhost/bootstrap.sh`), which is the diverse
      double-compile as well
- [x] Cross-compilation: a compiler for ARM, made by the Opoka compiler, makes the same code there
- [x] The compiler in Rust stays the source, the reference and the way back
- [ ] Not done: the driver's other commands, packages with dependencies, a cache between builds, speed (KNOWN_LIMITATIONS)

## Phase 7: complete (2026-12-23), see docs/TARGETS.md. What was planned:

- Descriptions of targets: data layouts, calling conventions, features, environments (hosted, freestanding, bare)
- AArch64 through both backends, tested with QEMU
- Programs without a system: own entry points, linker scripts, `@section`, interrupt handlers
- Later: RISC-V, and 32-bit addresses. WebAssembly with 64-bit addresses came on 2026-12-31 (TD-192)
