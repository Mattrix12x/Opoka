# Project status

**All 14 phases of the plan are complete** (2026-12-28), and [docs/MATURITY.md](docs/MATURITY.md) says what that means: good for experiments, not ready for production.

**Since then:** the interpreter checks the aliasing rules of unsafe code (TD-188). A small operating system in Opoka, a project of its own that is not published, has been the hardest test so far. It found a serious mistake of
the optimiser, which removed writes that were needed. A search from there closed two ways to break memory without `unsafe`, and 14 kinds of nonsense that was accepted. All of that is mended, and has tests.

**Next:** what the operating system finds, and the list in docs/MATURITY.md, §5.

## Where things stand

- **Programs run.** `opc` checks names, types, effects, failures, ownership and constants, runs programs in an
  interpreter that notices undefined behaviour, and compiles them to native executables with Cranelift.
- **Two representations** lie between a checked program and machine code: MIR, where ownership is followed, and
  LIR, close to the machine ([docs/IR.md](docs/IR.md)). Both are verified in every build and can be read as text.
  The backends see LIR only.
- **Programs are fast.** `opc build --release` optimises LIR ([docs/OPTIMISER.md](docs/OPTIMISER.md)) and lets LLVM
  make the code. Checks stay in every build, except those that are proved to hold.
- **AI can help to optimise without being trusted**: it may propose rewrite rules, which need a proof, and choose
  between ways that are all right.
- **Threads and tasks** ([docs/THREADS.md](docs/THREADS.md)): a scope lends to its threads what is around it, and cannot be
  forgotten. Locks, channels, and an executor for functions that wait. `opc test` tries 64 orders of each test with threads, and
  reports data races, orderings that are too weak, and threads that wait for ever, with a number that repeats the order.
- **Low-level code**: atomics with their orders, fences, volatile access to devices, and inline assembly.
- **Two kinds of processors, with and without an operating system**: x86-64 and ARM (AArch64), Linux programs, bare
  machines and kernels ([docs/TARGETS.md](docs/TARGETS.md)). ARM has only been seen in QEMU.
- **Works with other languages** ([docs/FFI.md](docs/FFI.md)): declarations are made from C headers and headers from Opoka, values travel
  by C's rules, and there are programs with seven C libraries, C++, Rust and Python.
- **All ways agree** on every test, trap, example and generated program: the interpreter, plain machine code, and
  code optimised by Cranelift and by LLVM.
- **Packages** come from directories and Git repositories, with versions that change only when somebody asks. A package promises which effects
  it has and whether it has unsafe code, and the compiler holds it to that.
- **One program has all tools**: `opc lint`, `test`, `bench`, `doc`, `lsp` and more, each with JSON for agents.
- **Linux and Windows.** On Windows, the compiler was built, ran a program in the interpreter, and gave
  the same LIR as on Linux, line by line (2026-12-23). Programs for Windows are made on Linux and tested in Wine 9 (2026-12-31); on Windows 11 itself, `web/waves` ran smoothly in its window (2027-01-01), and nothing else was tried there yet.
- **Agents** can run programs and tests and ask for types through the protocol. Many errors carry fixes, and
  `opc fix` applies those that are certain, several in one go.
- **Specification.** 369 rules. What is missing is in [KNOWN_LIMITATIONS.md](KNOWN_LIMITATIONS.md). Every example in its chapters gets the verdict that it states.
- **The language changes with what agents get wrong.** After the second check by hand, five rules became simpler
  (TD-090 to TD-094).
- `docs/TECHNICAL_DECISIONS.md` records the decisions of Phase 7 as TD-095 to TD-106, those of Phase 8 as TD-107 to TD-118, and those of
  Phase 9 as TD-121 to TD-151, those after the fourth check by hand as TD-152 to TD-158, those of Phase 10 as TD-159 to TD-166, those of Phase 11 as TD-167 to TD-171, and those of Phase 12 as TD-172 to TD-176, TD-177 to TD-182 after it, those of Phase 13 as TD-183 and TD-184, and those of Phase 14 as TD-185 to TD-187.

## What the measurements say

| Question | Result |
|---|---|
| Do the reference and the Rust parser agree? | On every example and on 60,000 damaged programs: tokens, first error, next tokens |
| Does one mistake spread? | 1.05 messages for one mistake; 99.6% of the other declarations stay usable |
| Are mistakes repaired? | 53 of 80 foreign spellings have a rewrite of their own. For random damage, the first fix is right in 71.7% |
| Does the borrow model fit systems code (E4)? | 92.0% of the signatures in 27 `no_std` crates, below the target of 95%. After adding `in *p`: 99.2% |
| Is the ownership check right? | On 150,000 random functions with the rules of today (TD-124), and 282,800 before, no unexplained difference from Rust's checker. The comparison found eight holes on the way, all closed |
| Is the generated code right? | 29,403 random functions do the same in the interpreter, as native code and in Rust, 3,031 of them on ARM too, and 3,228 more that pause again and again; 83,150 exact arithmetic checks; 699 operations of LIR on 286,510 inputs, through both backends |
| Is the optimiser right? | 172 rules are proved for all numbers. 438,000 random modules do the same before and after. Mistakes that were planted in it are found |
| Do the verifiers find what they should? | All 88,613 damaged graphs and functions, each by the right rule. 400,000 damaged texts crash nothing |
| Is the effect system right? | In 3,209 functions, the effects that the checker accepts cover what the code does |
| Do values travel as in C? | 850 random signatures with 225 random types, on x86-64 and ARM, against GCC and Clang: no difference |
| Are declarations from headers right? | 660 random types with 3,283 fields and 625 constants, on both, there and back: no difference. 171 headers of the system (20,252 functions), with every layout as Clang has it |
| How fast are the programs? | On 13 kernels, C with the same LLVM at `-O3` takes 1.04 times as long as Opoka with all checks, Rust 0.95 times, Zig 0.96; with four programs that use the libraries, C 1.18, Rust 1.00, Zig 1.02. With Cranelift, Opoka takes 1.43 times as long, and without `--release` 3.0 times |
| Are mistakes between threads found? | All seven typical ones in `tests/races`, in at most 64 orders. 38 of 47 orderings of the library that were weakened on purpose; the other nine are explained (TD-127) |
| How fast is the compiler? | 32,000 lines are checked in 0.45 s, built in 1.3 s, and optimised in 6.2 s (Rust 1.1, 1.7 and 6.5). After a change of one number: 0.22, 0.73 and 1.5 s (Rust 0.27, 0.41 and 0.77) |
| Does the library do what Rust's does? | `tests/tools/library.py`: on 180,000 random texts, paths, numbers and lists, 2.4 million lines of results, no difference. It found two mistakes first (`lines` at a last `\r`, paths that end in `/.`), both corrected. 123,858 decimal numbers were read as Rust reads them |
| Do the new borrowing rules agree with Rust? | 30,000 random functions after the last change: 18 that only Opoka refuses, all with nested borrows, none that only Rust refuses without a known reason |
| Are accepted programs sound? | Every function of up to three statements out of 50: 80,759 of 127,550 are accepted, and none does anything undefined. No campaign with the fuzzer found one either |
| Are checks removed only when they cannot fail? | The 44 rules about bounds are proved for all numbers of 8 to 128 bits |
| Do the tests reach the compiler? | 96.4 % of its lines. Of 121 small mistakes in the ownership checker, four suites noticed 87, and 9 more after cases were added |
| Do models write Opoka well (E2)? | Not known; nobody has paid for the experiment yet. In three checks by hand, three agents that had never seen the language got 36 of 36 easy programs right at once, 26 of 36 harder ones (35 after one message with their own errors), and of 18 larger ones 15 after one message and `opc fix` |

## Next

- The list in docs/MATURITY.md, §5.
- The language server in a real editor. On Windows, `new`, `run`, `test`, `lint` and `doc` were tried, and they work.
- E2 and E3, the experiments with many models, need a budget. Prompts in free chats, pasted by hand, do not count as E2 (`docs/research/experiments/manual-checks`).

## Main risks

| Risk | Mitigation |
|---|---|
| Models generate Opoka poorly because it is new (RESEARCH F1) | Familiar tokens, compact specification, typed holes, strong diagnostics; measured by E2 |
| The ownership model is too restrictive for systems code (H3) | Signatures are covered (E4). Bodies are tested when real code is ported (Phase 9); fallback in TD-010 |
| The specification outgrows a model's context (TD-033) | 33,800 words now, and a guide of 2,900 that is enough to start (TD-089). Size tracked per release |
