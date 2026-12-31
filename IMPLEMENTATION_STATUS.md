# Implementation status

States: **proposed → specified → implemented → verified**. Nothing is marked
beyond the state its evidence supports.

| Area | State | Evidence |
|---|---|---|
| Grammar (syntax) | implemented | `grammar/opoka.ebnf`: LL(1) with 0 conflicts (opspec); Lark LALR(1) agrees on every example |
| Lexical structure | implemented | chapter 02, LEX-1..22; the reference lexer checks every rule marked *opspec* |
| Syntax rules and canonical form | implemented | chapter 03, SYN-1..46, CAN-1..12; `opc fmt`; every example is a fixed point of it |
| Type system | implemented | chapter 04, TYP-1..54; `tests/run/rules_types.op` |
| Memory model | implemented | chapter 05, MEM-1..38; 25 worked examples with verdicts; E4: its signatures cover 99.2% of the borrows in 27 `no_std` Rust crates (TD-053) |
| Effects | implemented | chapter 06, EFF-1..20; compared with what the code of 3,209 functions does (TD-078) |
| Error handling | implemented | chapter 07, ERR-1..15 |
| Concurrency and memory model | implemented | chapter 08, CON-1..26 (RC11); threads, locks and channels in 64 orders in the interpreter and natively on x86-64 and ARM (`tests/hosted`); mistakes that have to be found (`tests/races`); 38 of 47 weakened orderings of the library are noticed, the others explained (TD-127) |
| Functions that wait (`opoka-mir/src/tasks.rs`), executor (`std.task`) | implemented | TD-126: `tests/run/tasks.op`, `tests/hosted/tasks.op`; 3,228 random functions that pause do the same as in Rust, in the interpreter and three ways as machine code for each of the two processors; no leaks under Valgrind |
| Modules and packages | implemented | chapter 09, MOD-1..22, TD-159 to TD-161; packages with versions, lock files, features and promises, from directories and Git repositories (`opoka-driver/tests/packages.rs`) |
| Compile-time evaluation and attributes | implemented | chapter 10, CMP-1..9, ATT-1..18 |
| Unsafe, hardware access | implemented | chapter 11, UNS-1..11, HW-1..6; volatile access in both modes, assembly on x86-64 and ARM (`tests/native`) |
| Calls to and from C | implemented | chapter 11, FFI-1..10, TD-107; random types and signatures against GCC and Clang, on x86-64 and ARM (`tests/tools/abi.py`) |
| Declarations from headers, headers from Opoka (`opoka-bind`) | implemented | TD-111, TD-116; random headers against GCC and Clang and back (`tests/tools/headers.py`); 171 headers of the system, with every layout as Clang has it |
| Other languages | implemented | TD-118; programs with C++, Rust and Python, and code that is optimised together with C (`tests/ffi`), on x86-64 only |
| Contracts and holes | implemented | chapter 12, CTR-1..9, HOL-1..5 |
| Program representation | implemented | chapter 13, REP-1..20; `kinds.txt` (106 kinds) validated by opspec, JSON Schema generated; the rows below |
| OP-Tree data model | implemented | `opoka-tree`: kinds generated from `kinds.txt`; schema validation; unit tests |
| Lexer and parser (Rust) | implemented | `opoka-syntax`: the same tokens, first diagnostic and next-token sets as the reference on every source and on 60,000 randomly damaged programs (1,500 in each test run) |
| Tree builder, comment attachment, canonical printer | implemented | REP-19 laws on every source that parses, on layout variants of them, on 9,000 generated trees and 3,000 generated comment layouts (TD-050) |
| OP-JSON, OP-Bin, hashes, DeclPaths | implemented | `opoka-tree` codecs and BLAKE3 hashes: round trips and unique encodings on the same sources; hashes unchanged by comments and layout; damaged and non-canonical input rejected |
| Nesting limits | implemented | REP-20, TD-051: 19 shapes of nesting at the limit, every pass on a 1 MB stack in an unoptimised build; deeper input gets a diagnostic |
| Error recovery | implemented | TD-054: on 16,410 programs with one damaged token, 1.05 messages for one mistake, and 99.6% of the other declarations keep their address and hash |
| Rules of form, undefined names | implemented | `form.rs`, `undefined.rs`: 36 rules that need no types, each tested under its code; no diagnostic on any program that the specification calls correct |
| Fixes | implemented | TD-052: rewrites for 53 of the 80 invalid examples, each pinned by a test; for damaged programs the first fix restores the original in 71.7% |
| Edits by address | implemented | REP-16..18, TD-055: writing every declaration and more than 3,500 nodes back changes nothing; 3,000 random batches |
| AI Interaction Protocol, `opc` | implemented | chapter 14, PRO-1..24, TD-056: 95 responses in six conversations, matched by a Rust test and an independent Python client; command-line tests |
| Types, effects, failures (`opoka-types`) | implemented | chapter examples and `opoka-query/tests` with the codes they must get |
| Ownership (`opoka-own`) | implemented | the examples of chapter 05, 141 cases, 150,000 random functions compared with Rust since TD-124 (282,800 before) |
| MIR, its verifier and text form (`opoka-mir`) | implemented | MIR-1..7; 20,852 damaged graphs of 11 kinds found; every graph of the test programs reads back |
| LIR, its verifier and text form (`opoka-lir`) | implemented | LIR-1..10; 67,761 damaged functions of 18 kinds found; every module reads back; 400,000 damaged texts crash nothing |
| Interpreter for LIR (`opoka_lir::run`) | implemented | all 130 test programs give the right result in it, with nothing undefined; the reference for the optimiser |
| Rewrite rules (`opoka-opt/rules.txt`) | verified | TD-079: each of the 172 rules proved by Z3 for 8 to 128 bits, and right for all numbers of 8 bits |
| Optimiser (`opoka-opt`) | implemented | 438,000 random modules, all test programs and generated programs do the same before and after; planted mistakes are found; each pass measured (`docs/OPTIMISER.md`) |
| Policies, profiles | implemented | TD-084, TD-087: a policy cannot change a result; wrong answers and old keys are reported; no live run with a model |
| LLVM backend (`opoka-codegen-llvm`) | implemented | TD-085: 699 operations on 286,510 inputs, every test and example, C in both directions, assembly; for x86-64 and ARM |
| Lowering to LIR, facts (`opoka-lower`) | implemented | all programs valid; every fact of every test program holds while it runs |
| Interpreter, native code (Cranelift), debug information | implemented | every test, trap and example in four ways, two of them optimised; 26,394 random functions compared with Rust; 699 LIR operations on 286,510 inputs |
| Inline assembly (`opoka-asm`) | implemented | x86-64 and ARM, as native code only, through both backends; tests for each, and errors with their places |
| ARM (AArch64) on Linux | implemented | TD-095: every test and example in three ways, 699 operations and 412 random functions, all in QEMU; no hardware |
| Programs without an operating system | implemented | TD-096 to TD-101: 112 tests in three ways on two emulated machines; interrupts; own start and script; the tools of GNU and LLVM |
| Code for kernels | implemented | TD-102: no instruction with floats or vectors in 35 tests; registers watched on both machines; a module in Linux 6.8, by hand |
| Libraries for C | implemented | shared and static, two in one program, only exported names visible (`tests/ffi/library`) |
| Features of processors | implemented | TD-104, TD-105: a program, Linux and Clang agree about this machine, and a program and Clang about five ARM processors |
| Incremental compilation, reproducible builds | implemented | builds are the same bytes cold, warm and without the store |
| Functions of a C compiler's library (`core.support`) | implemented | TD-097: compared with those of C on Linux, on x86-64 and ARM |
| Library | verified | `core`, `alloc`, `std` and the packages `json`, `parse`, `compress`, `crypto`, `unicode`: tests in `tests/run`, `tests/hosted`, `tests/native` and `tests/packages`; compared with other implementations (`docs/LIBRARY.md`, §5). Left out: TD-150 |
| Fixes for type errors | implemented | TD-069: a program before and after `opc fix` for each kind (`opoka-protocol/tests/fixes.txt`) |
| Vectors (`core.simd`) | implemented | TYP-25, TD-187: `tests/run/vectors.op`, each operation against single numbers in every way of running; `benchmarks/vectors.op` |
| Windows | done | TD-194: `x86_64-windows`, through LLVM; all of `tests/run` and `tests/hosted` passes in Wine 9. No sockets |
| WebAssembly | done | TD-192: `wasm64-none`, through LLVM; all of `tests/run` passes in Node |
| RISC-V | tried | TD-106: all 112 tests pass with the patch in `docs/trials`; not part of the compiler |
| Lints (`opoka-lint`) | implemented | TD-163: each of the 17 that are on by themselves has programs that show it and programs where it has to be silent; certain fixes leave programs without errors; no remark on the library, the tests and the benchmarks that is not true |
| Tests and measurements (`opc test`, `opc bench`) | implemented | TD-162: `opoka-driver/tests/tools.rs`; the statistics have tests of their own |
| Documentation (`opoka-doc`) | implemented | TD-164: every link in the pages of 81 modules leads somewhere; examples in comments are checked and run |
| Language server (`opoka-lsp`) | implemented | TD-165: a client that plays an editor asks for everything it offers (`opoka-driver/tests/lsp.rs`); 3,120 questions about damaged programs, answered in at most 0.4 s (`tests/tools/editor.py`). No real editor yet |
| Problems for other tools | implemented | SARIF 2.1.0, and JSON with rule, context and what is used (PRO-24) |
| Debug information | implemented | functions and lines always; variables with `--debug` (TD-166), read back with GDB in a test |
| Fuzzer (`compiler/fuzz`) | implemented | TD-167: campaigns in `docs/TESTING.md`, §6 |
| Rules about bounds (`opoka-opt/src/ranges.rs`) | verified | TD-170: 223 proofs by Z3; 449,793 answers of the compiler are those of the proved formulas |
| Builds on all processors, in parts, and kept | implemented | TD-173: `opoka-driver/tests/commands.rs` builds a program of 480 functions in every way, twice, after a change and back, and compares results and bytes |
| Comparison with other languages | implemented | TD-172: `benchmarks/compare.py`; results in `docs/PERFORMANCE.md` |
| Compiler in Opoka (`selfhost`), and what writes it (`compiler/port`) | implemented | TD-183: compiles itself, stages 1, 2 and 3 equal (`selfhost/bootstrap.sh`); the same output as the compiler in Rust for 76 programs in five stages and for 1,522 wrong programs; `opoka-driver/tests/selfhost.rs`. Only checking and writing code, see KNOWN_LIMITATIONS |
| Undefined behaviour of unsafe code, noticed by the interpreter | implemented | UNS-10, TD-185: `tests/undefined`, 16 kinds, and the aliasing rules (UNS-6, TD-188) |
| Evidence for each rule | implemented | `specification/evidence.txt`, checked by `opspec.py check` |

"Specified" means normative rules exist and their syntax is machine-checked. "Implemented" means that code
exists and the tests named here pass. "Partly" is explained in KNOWN_LIMITATIONS.md.
