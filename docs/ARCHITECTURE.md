# Opoka architecture

**Status:** Phase 1 deliverable (2026-12-19), brought up to date with what was built in Phases 3 to 5
(2026-12-23). Parts that do not exist yet name the phase that they belong to.
**Rationale:** [RESEARCH.md](RESEARCH.md), [DESIGN_PHILOSOPHY.md](DESIGN_PHILOSOPHY.md).
**Decisions referenced as TD-nnn:** [TECHNICAL_DECISIONS.md](TECHNICAL_DECISIONS.md).

This document describes the structure of the Opoka language system: how
programs are represented, how the compiler is divided into components, what
each component promises the next, and how the tools around the compiler
(diagnostics, the AI Interaction Protocol, testing, bootstrap) fit together.
It fixes interfaces and invariants. The language itself is defined in
[specification/](../specification/).

## 1. Overview

```mermaid
flowchart LR
  T["OP-Text (.op files)"] -->|parse| S["OP-Tree (syntax)"]
  S -->|print, canonical| T
  S -->|choose by target, write derived code| S2["OP-Tree of this build"]
  S2 -->|"names, types, effects, failures"| H["HIR (typed tree)"]
  H -->|lower with open type parameters| G["MIR, as written"]
  G -->|ownership| OK["Problems"]
  H -->|lower for one use, place destructors| M["MIR, one instance"]
  M --> I["Interpreter: constants, run, test, undefined behaviour"]
  M -->|"slots, then values"| L["LIR (SSA, block parameters)"]
  L -->|verify| CL["Cranelift backend"]
  L -- "optimise and verify" --> LL["LLVM backend (textual IR)"]
  L -. "Phase 7" .-> W["WebAssembly backend"]
  CL --> O["Object file"]
  LL -.-> O
  O -->|system linker| B["Executable; later libraries and kernel images"]
```

Every stage reports problems through one diagnostic model (§7), and every stage is a function of explicit
inputs. What survives from one run to the next is described in §3.4. MIR and LIR are verified each time they
are made, and in tests also after each pass of the optimiser (§4, §5).

## 2. Representations

*Updated in Phase 3 (2026-12-20): paths are written with `.` and borrows with `&`, as the
specification defines (SYN-6, TD-035).*

Opoka programs have one semantic model and several lossless projections of it
(DESIGN_PHILOSOPHY P1, TD-002).

| Representation | Purpose | Producer and consumer |
|---|---|---|
| **OP-Tree** | The semantic model: a typed tree of declarations and nodes with stable identities | Compiler-internal; every tool |
| **OP-Text** (`.op`) | Canonical text. What AI models read and write, what Git stores. | Models and the parser; the printer |
| **OP-Bin** | Compact, versioned binary encoding | Caches, packages, content hashing |
| **OP-JSON** | JSON projection with a versioned schema | Tools that are not models: indexers, analysers, CI |
| **Diagnostic view** | Rendering with resolved types and effects shown inline | Humans debugging, and models asked to explain |
| **HIR / MIR / LIR** | Compiler intermediate representations (§4) | Compiler-internal; textual forms for tests |

### 2.1 OP-Tree

- **Declarations** are the unit of identity, checking, caching and editing:
  functions, types, traits, implementations, constants, modules.
- **Nodes** inside a declaration have kinds from a closed, versioned set
  defined in the machine-readable specification (TD-033).
- **Trivia** that carries meaning (doc comments, ordinary comments, blank-line
  separation) is attached to nodes by fixed rules, so printing loses nothing
  (REP-3, TD-050).
- **Holes** are ordinary nodes with an optional name (P17, TD-032).
- **Spans** map nodes back to source text. Spans are *not* part of identity, so
  re-formatting never changes a declaration's identity or hash.

### 2.2 OP-Text

The properties that the Phase 2 syntax must satisfy (TD-003, TD-004, TD-005):
- context-free grammar, LL(1) as the target, with a lexer that needs no parser
  feedback;
- ASCII-only tokens, with Unicode allowed only inside string literals and
  comments;
- every declaration and statement begins with an introducer keyword;
- blocks are delimited by braces and statements are terminated explicitly;
- whitespace is insignificant to parsing;
- operator precedence is a partial order, so unrelated operators must be
  parenthesised;
- generics use `[ ]`, so `<` and `>` only ever mean comparison;
- each declaration can be parsed on its own.

The round-trip laws, tested on generated programs:

```
parse(print(tree)) == tree                  -- printing loses nothing
print(parse(text)) == canonical(text)       -- parsing then printing canonicalises
canonical(canonical(text)) == canonical(text)
```

### 2.3 OP-Bin and OP-JSON

OP-Bin is a deterministic encoding: fixed field order, length-prefixed,
versioned header, no padding and no pointers. It is designed for speed and for
hashing. OP-JSON mirrors OP-Tree one-to-one, with a JSON Schema published with
each language version. OP-JSON is for tools. Models are never asked to write
code bodies in it, because the evidence shows they write worse code that way
(RESEARCH §5.2).

### 2.4 Identity, hashing and addressing (TD-006)

| Concept | Definition | Used for |
|---|---|---|
| `DeclPath` | `package.module.item`, plus `impl` disambiguators | Stable identity; edit targets; diagnostics |
| `NodePath` | Path from the declaration root by child role and index, such as `body/stmt[3]/call/arg[0]` | Edit targets inside a declaration; diagnostics |
| Interface hash | BLAKE3-256 of the canonical OP-Bin of a declaration's *signature* | Early cutoff: dependents are rechecked only when it changes |
| Body hash | BLAKE3-256 of the canonical OP-Bin of the whole declaration | Caching of checking, lowering and code generation |

Names are part of the hashed content, unlike in Unison. Identity is the path,
not the hash, so files, Git and ordinary text tools keep working (RESEARCH
§2.18).

## 3. Compiler architecture

### 3.1 Implementation rules

The reference compiler is written in Rust (TD-001). These rules are enforced by
CI:

1. **Pure phases.** Each phase is a function from explicit inputs to outputs.
   There is no global mutable state and no ambient configuration.
2. **Deterministic data structures.** No iteration over randomly seeded hash
   maps on any path that affects output. Ordered maps or insertion-ordered maps
   are used, and parallel results are merged by stable keys (TD-021).
3. **Arenas and typed indices** for IR entities, in the style of Cranelift's
   entity maps. No reference-counted graphs.
4. **No panics on user input.** Every malformed input produces a diagnostic.
   The parser and checkers are fuzzed for this (§11).
5. **`#![forbid(unsafe_code)]`** in every crate except those that genuinely
   need it (code emission and JIT memory). Each exception is justified in that
   crate's README.

### 3.2 Crates

The compiler is a Cargo workspace under `compiler/`.

| Crate | Responsibility | What the others call |
|---|---|---|
| `opoka-target` | What the compiler knows about each machine that programs can run on, and what its processors can have (TD-095, `docs/TARGETS.md`). It depends on no other crate. | `Target::named`; `TARGETS`; `FEATURES`; `Build` |
| `opoka-tree` | OP-Tree data model, `DeclPath`/`NodePath`, OP-Bin and OP-JSON codecs, hashing. Its node kinds are generated from the specification. | `Node`, `Kind`, `path`, `hash`, `bin`, `json` |
| `opoka-diag` | The diagnostic object, fixes, positions, renderings, and the text of every rule | `Diagnostic`, `Fix`, `render`, `explain` |
| `opoka-syntax` | Lexer, table-driven LL(1) parser with recovery (TD-049), tree builder, canonical printer (TD-050), rules of form, fixes (TD-052), edits, choice of declarations by target (CMP-7), derived code (TD-059) | `check::check(module, text)` → tree and problems; `print`; `edit`; `cfg::select`; `derive::expand` |
| `opoka-library` | The source of `core`, `alloc` and `std`, built into the compiler, so that both always fit | `trees()` |
| `opoka-types` | Modules, imports, visibility, names, signatures, type checking, traits, generics, effects, failures, holes | `with_program(modules, target, work)`; `Program::check(which)`; `Program::body(function)` → HIR; `problems` |
| `opoka-mir` | Lowering HIR to MIR, for a generic function as written or for one set of arguments; layouts; what is destroyed where; which places hold a value | `ready(program, layouts, instance)` → MIR; `lower`; `Layouts` |
| `opoka-own` | Moves, initialisation, loans, dependences, linear values (TD-060) | `check(program, which)` |
| `opoka-interp` | Runs MIR in a memory where every access is checked (TD-062) | `run(program, function, host, steps)` → `Outcome`; `length` |
| `opoka-lir` | LIR: its model, builder, verifier, text form, facts and effects, `promote`, the one definition of its arithmetic, and an interpreter. It depends on `opoka-target` only. | `parse`, `Display`, `verify`, `promote`, `facts`, `effects`, `fold`, `run` |
| `opoka-lower` | MIR → LIR: layouts, calling convention, constants, tables (TD-071, TD-074) | `lower(program, layouts, job)` → `Module` |
| `opoka-asm` | Blocks of inline assembly → functions for the system's assembler (TD-075); the start of a program without a system, and the code around handlers of interrupts (TD-096, TD-100) | `plan`; `function`; `naked`; `start`; `handler` |
| `opoka-query` | The order of the checks, constants, and the store between runs (TD-065). Whoever asks something about a program asks here. | `check(modules, which, store)` → problems by module; `with_program` |
| `opoka-opt` | LIR → better LIR: passes, rewrite rules with proofs, decisions, profiles (§5, `docs/OPTIMISER.md`) | `optimise(module, options)`; `rules`, `prove`, `decide`, `profile` |
| `opoka-codegen-cranelift` | LIR → machine code and debug information | `object(module, name, store)` → bytes, and assembly |
| `opoka-codegen-llvm` | LIR → LLVM IR in text, and Clang makes an object of it (TD-085); what a processor with a name has (TD-105) | `text(module, name, cpu)`; `available`; `compile`; `cpu` |
| `opoka-link` | Calls the C compiler of a target: object files → a program (TD-064), a library or an image with a linker script (TD-096), assembly → an object. Finds the emulator that runs the result. | `Tools::of(target)`; `missing`; `runner` |
| `opoka-bind` | Headers of C → modules of Opoka, as Clang reads them, and exported functions → headers of C (TD-111, TD-116, `docs/FFI.md`) | `bind(job)` → `Bound`; `header_of(program, modules, from)` |
| `opoka-protocol` | The AI Interaction Protocol server (§8) | `serve(input, output, store)`; `handle(workspace, line)`; `Workspace` |
| `opoka-package` | Manifests, versions, lock files, and packages from directories and Git repositories (TD-159 to TD-161) | `load(dir, wanted)` → `Project`; `fetch` |
| `opoka-lint` | Remarks on programs without errors, and an analysis of the values that numbers can have, on MIR (TD-163, `docs/LINTS.md`) | `check(program, levels, which)` → remarks by module |
| `opoka-doc` | What modules offer, as pages, JSON and text, and the examples in comments (TD-164) | `describe(source)` → `Module`; `pages::site`; `examples::of` |
| `opoka-lsp` | The Language Server Protocol over a workspace (TD-165) | `serve(input, output, outside)` |
| `opoka-driver` | `opc`, the command line, with the runner of tests and measurements (TD-162). It holds no compiler logic. | — |

Phase 1 planned separate crates for name resolution, effects and contracts. They became modules of
`opoka-types` and `opoka-mir`: what a name means often depends on a type, an effect is part of a type, and a
contract becomes ordinary checks when a function is lowered. Tables generated from the specification are
embedded where they are used. No crate depends on one that comes later in the first table, except that
`opoka-interp` calculates constants for `opoka-types` through a function that `opoka-query` hands over.

Phase 1 planned a directory `toolchain/` with programs of their own for the language server, the documentation, packages, lints,
tests and measurements. They are commands of `opc` instead ([TOOLS.md](TOOLS.md)): they need what the compiler knows, and one
program cannot disagree with itself.

### 3.3 Phase contracts

Each phase guarantees an invariant that the next phase relies on.

| Phase | Guarantees to the next phase | Failure output |
|---|---|---|
| Parse | A complete syntax tree with error nodes in place of unparsable regions; spans for every node | Syntax diagnostics with expected-token sets and fixes |
| Names and signatures | Every name refers to one declaration or local, or is an error; signatures do not depend on any body | Names that do not exist or cannot be seen, with the nearest ones |
| Check bodies | Every expression has a type, every call its instance and its effects; coercions are explicit; holes carry expected types | Type, trait, effect, failure and hole diagnostics |
| Lower to MIR | Control flow, places, moves, copies and contract checks are explicit | `LIMIT` for what this compiler cannot translate |
| Ownership | No use after move, no aliasing violation, no escaping borrow, linear values consumed exactly once | Diagnostics that name both of the conflicting places |
| Constants | Every constant and static of a program without type parameters has a value | The trap or the rule that the calculation broke |
| Place destructors | Every value is destroyed once on every way, with flags where that depends on the way | None |
| Lower to LIR | One function for each set of arguments; machine types; explicit memory operations; signatures that every backend uses as they are | `LIMIT` for what this compiler cannot translate, such as structs by value in C calls |
| Code generation | An object for this machine, the same bytes each time | What the backend does not have, by name |
| Optimise | Semantics preserved, each pass verified | Internal errors only |

A function is handed on only if all checks before passed for it. A module whose problems are known is still
checked further where that is safe, so one mistake does not hide others.

### 3.4 Incremental compilation (TD-018, TD-065)

| Kept | Key | Used when |
|---|---|---|
| A module is correct | Compiler build, target, the module's text, and the interface hash of every other module (their whole text if a constant is calculated by a call) | The same check is asked for again |
| The machine code of a function | Compiler build, Cranelift's settings, and the function in Cranelift's representation | Any later build contains the same function |
| The optimised form of a function | Compiler build, target, features, the program's directory and first file, and all that the optimiser can see from this function: its code, every function and all data that can be reached from it, which of those are optimised before it, and whether each has a single call (TD-177) | A later build with `--release` of the same program, unless something is asked of the optimiser |
| The object file of a part of a program | Compiler build, what Clang says about itself, target, processor, and the part as LLVM IR | Any later build contains the same part |
| All object files of a program | Compiler build, the options, and the texts of all modules | Nothing has changed: then the linker is all that runs |

Changing a body leaves the interface hash of its module alone, so only that module is checked again. That is
"early cutoff" (H7). The store is a directory of files in the user's cache, which any number of runs can share.
Results are the same with and without it. Within a run, bodies are checked and lowered on demand and each at
most once.

**Several processors** (TD-173) read the files, optimise functions that do not call each other, make machine code with
Cranelift, and run Clang for the parts of a program that has more than 8,000 operations (`opoka-opt/src/parts.rs`). A part is
what comes from one or several files, up to 5,000 operations. What is made depends on the program only, never on the number of
processors or on who was faster. Checking and lowering run on one.

A long-running server that keeps checked declarations in memory, and checks in parallel, are left for when
measurements ask for them.

### 3.5 Order of semantic analysis

1. Parse all files. Leave out what is not for this target, and write the derived implementations.
2. Collect declarations by module, then imports, then signatures. No body is needed.
3. Check each body against the signatures: names, types, effects and failures in one walk, because each needs
   the others. A type that needs a number, such as the length of an array, has it calculated on the spot.
4. Lower each function as it is written, with open type parameters, and check its ownership. Closures come
   before the function that contains them.
5. Calculate every constant and static.
6. Check that modules import each other without cycles.
7. To run or build: lower each function for each set of arguments that is used, starting from `main`, the
   tests or the exported functions. Translate all of them to LIR. Generate code. Link.

## 4. Intermediate representations (TD-014)

### 4.1 HIR

HIR is a typed tree of its own (TD-057). Every node has a type and the span of the syntax node that it comes
from, so diagnostics and edits always refer to what the author wrote. Everything implicit is written out in
it: borrows of receivers, dereferences, coercions, calls behind operators.

### 4.2 MIR

MIR is a control-flow graph of basic blocks. Statements operate on *places*
(locals and projections such as fields and indices), which is the right shape
for ownership checking, as Rust's MIR shows.

- Every move, copy, borrow and drop is explicit.
- Calls record what is called and where a failure leads.
- Contracts and traps are ordinary checks.
- Types are erased only where they must be: effects are not in the graph (TD-061).

What ownership needs is checked on MIR by `opoka-own`. The verifier checks each graph after it is made and
after destructors have been placed: rules MIR-1 to MIR-7 in [IR.md](IR.md).

### 4.3 LIR

LIR is SSA with block parameters and machine types (TD-070). Memory operations are explicit and say their
alignment, order and volatility. Calls have the signature that the machine code will have. Assembly and
fences are operations like all others.

What Opoka's types guarantee comes along as facts on parameters, results and loads: exclusive borrows, sizes
and alignments behind pointers, ranges of numbers. Effects come along as `may [..]`. A C compiler cannot know
most of this, and it is what should let safe Opoka be optimised as far as unsafe C.

The verifier checks rules LIR-1 to LIR-10 when a function is finished and again before code generation.
[IR.md](IR.md) is the reference for both representations: grammar, types, memory, facts, operations and rules.

### 4.4 Textual forms

`opc emit` prints LIR and `opc emit --mir` MIR. Both forms are read back as exactly what was printed, which a
test checks for every graph and function of the test programs. `opc check`, `build` and `run` take `.lir`
files. Tests of passes are written as text in and text out.

### 4.5 Hardware operations

Built: atomics with their orders, fences, volatile access (chapter 11), inline assembly for x86-64 and ARM (TD-075),
functions that are assembly alone and handlers of interrupts (TD-098, TD-100), and questions about the processor
(TD-104). Inline assembly is a structured operation with explicit inputs, outputs, clobbers and options; Rust's
`asm!` is the model. Vectors are a type of the library (`core.simd`, TD-187). Address spaces exist in LIR and not in the language.

Barriers, cache maintenance and special registers are written as assembly. A registry of typed intrinsics for each
processor was planned for Phase 7. It is not there: one line of assembly with its reason says the same.

### 4.6 Compile-time evaluation (TD-008)

Compile-time code runs in the MIR interpreter: deterministic, sandboxed, with a
fuel limit and no ambient I/O. The only inputs it can read are build inputs
declared in the package manifest, and those are content-hashed, so results are
cacheable and reproducible. The same interpreter runs tests and, for unsafe
code, checks for undefined behaviour in the way Miri does for Rust. `core.build.embed("path")` reads a
build input (CMP-5).

## 5. Optimisation architecture (TD-026)

`docs/OPTIMISER.md` describes the optimiser, how it is tested and what it is worth. Its structure:

- **Passes** are functions from LIR to LIR. They go over one function after another, each after those that it
  calls, until nothing changes. After every pass the verifier runs in tests and in debug builds of the compiler.
  No pass depends on another one.
- **Rules** for algebraic simplification are data. One is admitted only with a proof by an SMT solver for all
  numbers (TD-079). They are applied in one walk that also reuses what has been calculated and knows what
  branches have tested. The e-graph that was planned here is not needed (TD-080).
- **Checks** go only if it is proved that they cannot fail (TD-082). There is no switch that turns them off.
- **Policies.** Every choice without a proof is asked for with a key and written down with its reason. The answers
  can come from a file, whoever wrote it: a rule of thumb, a search or a model. Policies choose; they never
  transform (P13, P14, TD-084).
- **The whole program** is one module of LIR before anything is optimised, so nothing is left for link time.
- **Benchmarks.** Each pass is measured by leaving it out: `benchmarks/run.py --each` (TD-028).

Where it stops: loops keep their shape, and vectors, scheduling, instruction selection and registers belong to the
backends.

## 6. Backends, targets and linking

### 6.1 Backends (TD-015)

| Backend | Role | Phase |
|---|---|---|
| MIR interpreter | Reference semantics; compile-time evaluation; tests; UB detection | 4, built |
| Cranelift | First native backend. Fast compilation; pure Rust dependency. For x86-64 and ARM. | 4 and 7, built |
| LLVM, via textual IR | Release builds, for the same machines. Opoka writes LLVM IR in text and Clang compiles it, version 16 or later. That needs no LLVM headers or C++ API (TD-085). | 6, built |
| WebAssembly | Through LLVM, once somebody needs it. A trial passes all tests (TD-106). | open |
| Own native backend | Only if measurements show Cranelift and LLVM cannot meet compile-time or control requirements | After 12 |
| C | Optional portability and bootstrap path, as in Zig and Nim | Deferred |

Every native backend is tested differentially against the interpreter (§11).

### 6.2 Targets and environments

`docs/TARGETS.md` lists them. A target is a kind of processor and an *environment*:
- **an operating system** and its C library: `x86_64-linux`, `aarch64-linux`;
- **none**: Opoka's own support functions, a start and a linker script (`x86_64-none`, `aarch64-none`);
- **a kernel**: the same without registers for floats and vectors (`x86_64-kernel`, `aarch64-kernel`).

What is made are executables, static and shared libraries, object files, and images laid out by a linker script. The
language never assumes an operating system at run time. Everywhere, addresses have 64 bits.

### 6.3 Linking and debug information (TD-016)

Object files are written with the `object` crate (ELF, Mach-O, COFF). The system's C compiler links them
(TD-064). DWARF debug information is produced through `gimli`: functions, lines and unwinding, and with `--debug`
also variables and their types (TD-166). For programs without a system, `opc` writes a linker script (TD-096). An own linker is deferred.

## 7. Diagnostics (TD-019, TD-052, TD-054)

One structured object describes each problem, and chapter 14 §3 of the specification defines it. The
crate `opoka-diag` holds the object and turns it into human text, JSON and compact text for models.
SARIF and LSP renderings come with the toolchain (Phase 10). This is what `opc check --json` says about
`let mut n: u32 = self.count;` in a method:

```json
{
  "code": "SYN-16",
  "severity": "error",
  "message": "unexpected 'mut'; expected a pattern",
  "module": "counter",
  "span": { "start": 93, "end": 96, "line": 7, "col": 13 },
  "decl": "counter.Counter.error.0",
  "found": "'mut'",
  "expected": ["a pattern"],
  "hint": "mutable bindings are declared with `var`, as in `var count: u32 = 0;`",
  "fixes": [
    { "title": "declare it with `var`", "grade": "auto",
      "replace": [ { "start": 89, "end": 96, "text": "var" } ] }
  ]
}
```

- **Codes are rules.** The code is the ID of the rule that is broken, so the specification explains
  every code and there is no second registry to keep in step. `opc explain CODE` prints the rule.
- **Fixes have been tried** (TD-052). `auto` means that nothing else is possible, and `review` that
  someone has to decide.
- **Checks say what they cover** (PRO-12): syntax, form, names, types, effects, ownership and constants. What
  this compiler cannot do is an error with the code `LIMIT`, never ignored.
- **Later checks stay quiet about earlier problems.** Ownership is checked only for functions whose types are
  right, and what follows from a reported problem is not reported again.
- **Deterministic order.** Module, then position, then code.

## 8. AI Interaction Protocol (TD-020, TD-056)

The protocol gives any AI agent, from any provider, the operations the research says it needs
(RESEARCH §5.4–§5.8). Chapter 14 of the specification defines it. It is JSON-RPC 2.0 over standard
input and output, in the crate `opoka-protocol`. `opc serve` runs the server, and `opc call METHOD` runs one
method from a shell. There is no network access and no vendor-specific field.

### 8.1 Methods

One table in `opoka-protocol/src/methods.rs` lists the methods with their parameters. It checks requests
and produces what `describe` returns, and a test holds it against the table in chapter 14.

`run` and `test` run code in the interpreter, with limits and without access to anything outside (TD-068).
`type_of` gives the type of an expression, and `holes` gives for each hole the expected type, the allowed
effects and the names in scope. The types that can come next in an unfinished program are not offered yet. A
method that returns the compact specification for models (TD-033) waits for E2, which is what decides its
content.

### 8.2 Edits

Edits address declarations by `DeclPath` and nodes by `NodePath` (REP-16 to REP-18). When a *model*
writes edits, code travels in a plain-text envelope, never inside JSON strings, because JSON escaping
measurably degrades model-written code (RESEARCH §5.2, §5.6). All addresses in a batch refer to the program
before the batch (TD-055).

Each declaration parses on its own, so `replace-decl` is always available, also for a declaration that
did not parse, which has an address like any other. It is as robust as rewriting a whole file, at a
fraction of the size.

### 8.3 Relation to LSP

Editors get a Language Server Protocol server built on the same queries
(Phase 10). Methods that LSP lacks, such as prefix checking, holes and atomic
edit batches, are exposed as LSP extensions, in the spirit of ChatLSP (RESEARCH
§5.5).

## 9. Runtime and libraries (TD-024)

| Layer | Requires | Contents |
|---|---|---|
| `core` | Nothing: no OS, no allocator | Primitive types and operations, traits, optional and error types, views and slices, atomics, intrinsics, formatting core, panic/trap interface |
| `alloc` | An allocator capability | Allocator interface, owned heap types, collections |
| `std` | A hosted OS | Files, processes, threads, networking, time, environment |
| Optional packages | As declared | Cryptography, compression, serialisation, parsing, and the rest of the directive's Phase 9 list |

What a running program needs besides its own code:
- a start: `main` for a program of the system, and `_start` without one (`opoka-asm`);
- what happens after a trap: `std.rt` writes a message and ends the program. Without a system, the program says what
  happens (`@trap_handler`), and also where memory comes from (`@global_allocator`);
- without a system, `core.support`: `memcpy`, the division of 128-bit numbers and similar functions, in Opoka (TD-097).

There are no global constructors, hidden threads or hidden allocation.

## 10. Determinism and reproducibility (TD-021)

- No randomly seeded hashing on output-affecting paths. Iteration order is
  always defined.
- Parallel work is merged in stable-key order. Diagnostics are sorted.
- No timestamps in outputs. Paths are remapped to package-relative form.
- Every external tool that affects output, such as Clang for the LLVM backend,
  is pinned by version and recorded with a hash in a build manifest.
- `opc build --verify-reproducible` builds twice in clean directories and
  compares the outputs bit for bit. CI runs it on every change.

## 11. Testing architecture (TD-027)

| Layer | What it checks | Where |
|---|---|---|
| Unit tests | Each crate's internals | in the crates |
| Round-trip properties | Generated OP-Trees survive print → parse, OP-Bin and OP-JSON exactly | `opoka-syntax/tests` |
| Grammar conformance | The Rust parser and the Python reference agree on valid, invalid and damaged programs | `opoka-syntax/tests` |
| Semantic suites | Each case states the codes that it must get, or that it must pass | `opoka-query/tests`, chapter examples |
| Run-pass programs | Every program and test does what is recorded, in the interpreter and as native code; assembly as native code only | `tests/run`, `tests/hosted`, `tests/native`, `examples` |
| Threads | Each test in 64 orders in the interpreter, which finds races and threads that wait for ever; mistakes that it has to find (TD-127) | `tests/hosted`, `tests/races` |
| Traps | What each trap says and where | `tests/traps` |
| Generated arithmetic | Every width and operation against exact values | `tests/tools/arithmetic.py` |
| Second opinion from Rust | Random functions: which are refused, and what the others do (TD-067), also if they pause in between (TD-126) | `tests/tools/borrows.py`, `behaviour.py` |
| C | Calls in both directions, libraries that C programs use, and programs that use seven libraries of the system | `tests/ffi`, `opoka-driver/tests/foreign.rs` |
| The ABI | Random types and signatures: layouts, and values that travel in both directions, against GCC and Clang (TD-107) | `tests/tools/abi.py` |
| Headers | Random headers through `opc bind`, against GCC and Clang, and back through `opc header` (TD-111, TD-116) | `tests/tools/headers.py` |
| Other languages | Programs together with C++, Rust and Python, and code that is optimised together with C (TD-118) | `tests/ffi`, `opoka-driver/tests/foreign.rs` |
| Other machines | The same tests and random operations for ARM in QEMU; programs without a system on two emulated machines; every instruction of code for kernels (`docs/TARGETS.md`) | `opoka-driver/tests` |
| Processors | What a program finds out about its processor, against Linux and Clang | `opoka-driver/tests/features.rs` |
| Reproducibility | Builds give the same bytes, with and without the store | `opoka-driver/tests` |
| Protocol | Recorded conversations, played by two clients | `specification/protocol` |
| Verifiers | Damage to MIR and LIR of real programs, 29 kinds, each found by the right rule (TD-072) | `opoka-query/tests`, `opoka-lower/tests` |
| LIR operations | 699 operations and types on 286,510 rows of inputs: both backends and the interpreter of LIR against Rust | `opoka-codegen-cranelift/tests` |
| Damaged LIR text | Nothing crashes, and what the verifier accepts becomes code or a documented refusal | the same |
| Facts | Every fact of every test program holds while it runs (TD-073) | `opoka-driver/tests` |
| Rewrite rules | A proof on record for each rule, all numbers of 8 bits, and wrong rules that have to be refused (TD-079) | `opoka-opt/tests/rules.rs` |
| Passes | Random functions and all test programs do the same before and after, with passes left out too; what each pass has to achieve; bounds of all operations on 8 bits | `opoka-opt/tests` |
| Backends | Each program in the interpreter, unoptimised, and optimised by Cranelift and by LLVM | `opoka-driver/tests/programs.rs` |
| Effects | What the checker accepts covers what the code of 3,209 functions does (TD-078) | `opoka-lower/tests` |
| Fixes | Programs before and after `opc fix`, one for each kind | `opoka-protocol/tests/fixes.txt` |
| Fuzzing | Programs changed as trees and guided by coverage; damaged LIR, messages, manifests and comments (TD-167) | `compiler/fuzz` |
| Whole programs | The same program in Opoka and in Rust, in four ways to run it (TD-168) | `tests/tools/programs.py` |
| Completeness | Each feature, code and command has a test (TD-169) | `opoka-query/tests/features.rs`, `codes.rs`, `opoka-driver/tests/commands.rs` |
| Proofs | Rules about bounds for all numbers; every short function against the ownership rules (TD-170) | `tests/proofs`, `opoka-query/tests/small_scope.rs` |

Planned with the parts that they test:

| Layer | What it checks |
|---|---|
| ARM hardware | What QEMU cannot show, such as the order of memory accesses |
| Benchmarks | Performance thresholds in CI (TD-028); 13 kernels are in `benchmarks/kernels` |

Every language feature has positive, negative and, where it affects code
generation, differential tests (directive, Phase 11).

## 12. Bootstrap and self-hosting (TD-025)

- **Stage 0** is the Rust reference compiler, `opc-rs`, built by Cargo.
- **Stage 1** is the Opoka compiler written in Opoka (`opc-ax`), compiled by
  stage 0.
- **Stage 2** is `opc-ax` compiled by stage 1. **Stage 3** is `opc-ax`
  compiled by stage 2.
- **Fixpoint:** stage 2 and stage 3 must be bit-identical.
- **Diverse double-compiling:** `opc-rs` and stage 2 each compile `opc-ax`,
  and each result then compiles `opc-ax` again. The two final binaries must be
  bit-identical.

The Rust compiler is never retired. It remains the bootstrap root, the
reference oracle for differential testing, and the recovery path (directive,
Phase 13). Self-hosting starts only after the criteria in TD-025 are met.

This is done (TD-183). `selfhost/` is the package with the compiler in Opoka, and `compiler/port` is the tool that
writes it from the sources in Rust. `selfhost/bootstrap.sh` goes from stage 0 to stage 3 and compares.

## 13. Repository layout

```
opoka/
├── README.md  PROJECT_STATUS.md  ROADMAP.md  IMPLEMENTATION_STATUS.md
│   CHANGELOG.md  KNOWN_LIMITATIONS.md        tracking files, created at the start of Phase 2
├── docs/                 RESEARCH.md, DESIGN_PHILOSOPHY.md, ARCHITECTURE.md,
│   └── research/         TECHNICAL_DECISIONS.md, and research experiments
├── specification/        machine-readable grammar, node kinds, typing rules,
│                         diagnostic registry, and the prose specification
├── compiler/             Cargo workspace: the crates in §3.2; port/, which writes selfhost/
├── selfhost/             the compiler in Opoka, and the script that lets it compile itself
├── stdlib/               core/, alloc/, std/ (Opoka source)
├── tests/                programs that run, traps, C interoperability, comparison tools
├── benchmarks/           suites against C, C++, Rust and Zig, with recorded results
└── examples/             programs that run, with what they write
```

## 14. Mapping to the directive's phases

| Directive phase | Components | Exit evidence |
|---|---|---|
| 2: language design | `specification/`, E4, E5 | Machine-readable grammar checked to be LL(1); typing rules; ownership model on paper with worked counterexamples |
| 3: AI-native representation | OP-Tree, OP-Bin, OP-JSON, AI Interaction Protocol, E2, E3 | Round-trip tests; protocol conformance tests; first E2 results |
| 4: compiler | `opoka-syntax` … `opoka-codegen-cranelift`, `opc` | Real Opoka programs compile and run natively and in the interpreter, with matching output |
| 5: IR | MIR, LIR, verifiers, textual forms | Verifier rejection suite; pass tests |
| 6: optimisation | `opoka-opt`, LLVM backend | Each optimisation benchmarked and differentially tested |
| 7: backends | Cranelift, LLVM; environments | Programs without a system start under emulation; code for ARM; a module in Linux |
| 8: FFI | C ABI, `extern`, layouts | ABI test matrix against Clang |
| 9: standard library | `stdlib/` | `core` passes on a freestanding target |
| 10: toolchain | `opoka-package`, `opoka-lint`, `opoka-doc`, `opoka-lsp`, `opc` | LSP, docs, package manager and test runner, each with tests |
| 11: testing | §11 | Coverage report; fuzzing campaigns logged |
| 12: performance | `benchmarks/` | Reproducible comparison report |
| 13: self-hosting | §12 | Stage fixpoint and diverse double-compiling pass |
| 14: maturity | All | Status report backed by evidence |

## 15. Development environment (inspected 2026-12-19)

| Tool | Version | Notes |
|---|---|---|
| Rust | 1.97.0, Cargo 1.97.0 | Reference compiler toolchain. Only `x86_64-unknown-linux-gnu` is installed. |
| Clang, LLD | 18.1.3 | C23 with `<stdckdint.h>`; compiles textual LLVM IR; LLD available |
| LLVM | 18, shared libraries and tools (`llc`, `opt`) | No development headers, so the C++/C API is not available without installing them. This favours the textual IR route. |
| GCC | 13.3 | Second C compiler for ABI and differential testing |
| Zig | 0.17.1 (PyPI `ziglang`) | For E1 and Phase 12 comparisons |
| Python, Node | 3.13, 22 | Research tooling |
| Added | Z3 5.5.0, from PyPI | Proofs of rewrite rules (TD-079) |
| Added | QEMU 8.2.2 (programs and machines), GCC 13.3 and the C library for ARM, from Ubuntu's packages | Tests of Phase 7 |
| Not present | ARM hardware | |
| Machine | x86-64, 2 cores, 7.8 GiB RAM | Keep build parallelism modest |
