# Opoka Phase 1 research report

**Status:** Phase 1 deliverable, complete. **Date:** 2026-12-19.
**Companion documents:** [DESIGN_PHILOSOPHY.md](DESIGN_PHILOSOPHY.md),
[ARCHITECTURE.md](ARCHITECTURE.md), [TECHNICAL_DECISIONS.md](TECHNICAL_DECISIONS.md).

This report surveys the languages, compiler technologies and research results
that bear on Opoka, a systems programming language whose primary author is an
AI. Its job is to say, with evidence, what Opoka should adopt, adapt or reject.
It does not specify the language. That is Phase 2.

## How to read the evidence

Every claim that drives a decision carries one of these labels:

| Label | Meaning |
|---|---|
| **[M]** | Measured in this repository; the script and data are in `docs/research/experiments/`. |
| **[P]** | Primary source: peer-reviewed paper, specification, official release notes or project documentation. |
| **[S]** | Secondary source: press, vendor case study or a reputable technical blog reporting primary data. |
| **[A]** | Anecdotal: issue trackers, forum threads, individual practitioner reports. Never sufficient alone. |
| **[J]** | Engineering judgement: reasoning from the above, stated so it can be challenged. |
| **[H]** | Hypothesis: a claim Opoka relies on that has not been tested yet, with the experiment that will test it. |

"Current status" statements describe the state of each project as of December
2026, checked against sources found during this research.

---

## 0. Findings that drive the design

These fifteen findings carry most of the weight in the Phase 1 decisions.
Sections 2 to 6 give the detail.

| # | Finding | Evidence | Consequence for Opoka |
|---|---|---|---|
| F1 | A brand-new language starts with no training data, and models do badly on languages they have barely seen. On EsoLang-Bench, frontier models that score 85–95% on mainstream benchmarks score 0–11% on esoteric languages, and few-shot examples gave no significant improvement. Interpreter feedback loops gave 2–3× gains. | [P] §5.1 | Opoka must be learnable from what models already know: familiar token shapes, a small regular grammar, a compact machine-readable spec, and a very fast check-and-repair loop. |
| F2 | For coding agents, token cost is dominated by repair loops, not by how terse the syntax is. At matched difficulty OCaml cost up to 1.69× Python's tokens, mostly in compile-fix cycles. Grammar-level compression saved about 10–13% (SimPy), and only about a quarter of code tokens are syntax at all. | [P] §5.3 | Optimise for programs that are right the first time and for short repair loops, not for compression. |
| F3 | In E1, a Unicode-symbolic notation saved no tokens despite using 29% fewer characters. Explicit-AST encodings cost 2× (S-expression) to 11× (pretty JSON objects) the tokens of Rust. Meaningless ASCII sigils were the only large saving (29%). | [M] §6 | A textual surface syntax, ASCII-only, keyword-led. No symbolic compression; no AST-as-JSON authoring. |
| F4 | Models write measurably worse code when it is wrapped in JSON. Escaping errors account for much of the loss. | [P]/[S] §5.2 | Code travels as plain text. JSON is used for metadata, diagnostics and queries, never for code bodies written by a model. |
| F5 | Constrained decoding works. Context-free grammar constraints are available in a major commercial API and in open inference engines. Type-constrained decoding more than halved compile errors, and 94% of the compile errors in that study were type errors. | [P] §5.4 | The grammar must be context-free with a simple lexer, published as a machine-readable grammar. Typing must be checkable on a partial program, left to right. |
| F6 | Feeding a model the expected type and bindings at a "hole" improves completions. Without type context, models invent types. | [P] §5.5 | Typed holes are part of the language. The compiler answers "what fits here?" queries. |
| F7 | Models confuse languages that look alike, and drift toward the language in which they can produce valid code. | [P] §5.9 | Reuse familiar spellings only where Opoka's meaning is the same. Where the meaning differs, spell it differently ("no false friends"). |
| F8 | Compiler-guided repair works for strict languages: an LLM tool fixed about 74% of real-world Rust compile errors. | [P] §5.8 | Diagnostics are the main interface between Opoka and its author. They must be structured, precise and carry repairs. |
| F9 | How tractable verification is for an AI depends on language design. Off-the-shelf models produced verified programs 82% of the time in Dafny, 44% in Verus and 27% in Lean. A second benchmark found models stuck on syntactic and semantic barriers in Verus and Lean. | [P] §3.4, §5.11 | Contracts should be discharged automatically by SMT, Dafny and SPARK style. Proofs that need manual construction come last, if ever. |
| F10 | Memory safety by construction pays off at scale. In 2025, memory-safety bugs fell below 20% of Android's vulnerabilities, with Rust code showing roughly 1000× lower memory-safety vulnerability density than C and C++. Rust in the Linux kernel stopped being experimental in December 2025. | [S]/[P] §3.8 | Safety is the default and costs nothing at run time. Unsafe code is explicit, scoped and visible. |
| F11 | Most code needs no lifetime annotations under mutable value semantics (Hylo). Fast borrowed views still need declared lifetime dependence, which Swift added for `Span` in 6.2. Rust is itself moving toward lifetimes named by the place they borrow from. | [P] §3.3 | Value semantics by default, plus non-escapable views whose dependence names a parameter or place. No free lifetime variables. |
| F12 | Getting a borrow checker right is slow: Rust's next-generation checker took from 2018 to 2026 to reach nightly as "Polonius alpha". Rust's aliasing model for unsafe code was only formalised in 2025 (Tree Borrows). | [P] §3.3 | Specify the ownership and aliasing model formally from the start, and keep it smaller than Rust's. |
| F13 | Compiler infrastructure: Cranelift produces code roughly comparable to unoptimised LLVM output, but compiles faster. Zig's own x86 backend made debug builds 5× faster. V8 left Sea of Nodes for a control-flow-graph IR. Cranelift runs an e-graph optimiser in production. | [P]/[S] §4 | Own SSA IR with block arguments, verified between passes. Cranelift first for native code, LLVM for peak optimisation, an own backend only when measurements justify it. |
| F14 | Bootstrapping can be made small and auditable: Zig bootstraps from a checked-in WebAssembly build plus a 4,000-line converter, needing only a C compiler. Diverse double-compiling counters trusting-trust attacks. | [P] §3.5 | The Rust compiler is kept permanently as the bootstrap root and reference. Self-hosting must reach a reproducible fixpoint. |
| F15 | The industry is converging on explicit capabilities (Zig's allocator and I/O parameters), definition-checked generics (Carbon, Rust, Swift), contracts and static reflection (C++26), pointer provenance (Rust 1.84) and data-race freedom by typing (Rust, Swift 6, OxCaml, Pony). | [P] §2 | Opoka adopts these, made explicit and machine-checkable. |

---

## 1. Scope and method

**Scope.** Every language and concept the directive names (§2, §3). Seven more
systems were added because they bear directly on Opoka's choices: Hylo, Vale,
Austral, Koka, Mojo, Unison and Lean/Idris (§2.18). AI-oriented program
representation is treated on its own (§5).

**Sources.** Specifications, release notes, project roadmaps and peer-reviewed
papers came first. Press and vendor material was used only where it reports
primary data. Community reports are labelled [A] and never carry a decision
alone. Sources are linked inline and collected in §9.

**Measurement.** One experiment was run in Phase 1 (E1, §6): the token cost of
one program written in fourteen notations, under tokenizers from three vendors.
The Rust, C and Zig versions were compiled and tested to ensure they are real,
equivalent programs.

**Limitations.** No experiment in Phase 1 measures how reliably models
*generate* Opoka. That cannot be measured until Opoka exists, and it is planned
as E2 (§8). Every claim in this report about generation reliability therefore
rests on published studies of other languages, and is marked accordingly.

---

## 2. Language survey

Each entry gives the current status, what Opoka should learn, what it should
avoid, and a verdict. The verdicts are collected in §7.

### 2.1 C

**Status.** C23 was published as ISO/IEC 9899:2024. It adds `nullptr`,
`constexpr` objects, `typeof`, bit-precise `_BitInt(N)` integers, `#embed`,
standard attributes, and checked integer arithmetic in `<stdckdint.h>`. E1's C
sample uses `ckd_add`, and it compiles with Clang 18 [M].

**Learn.** C's ABI is the common interface of all native software. Its
freestanding/hosted split is the right model for code that runs without an
operating system. Its compilation model is simple, and its runtime is nearly
empty.

**Avoid.** C has pervasive undefined behaviour: signed overflow, strict
aliasing, uninitialised reads and data races. Its implicit conversions and
integer promotions hide mistakes. Its textual preprocessor and header files make
the program a reader sees differ from the program the compiler sees. It has no
modules, generics or structured error handling. In E1 the closest C equivalent
of a 40-line Rust program needed 43% more tokens and could not express the
generic function at all [M].

**Verdict.** *Adopt* the C ABI as Opoka's foreign-function baseline, the
freestanding concept, explicit-width integers and checked-arithmetic intrinsics.
*Reject* the preprocessor, header files, implicit conversions and undefined
behaviour in safe code.

### 2.2 C++

**Status.** C++26 was finalised in March 2026. It adds static reflection,
contracts, the `std::execution` sender/receiver model, `std::simd` and standard
library hardening
([Sutter, March 2026](https://herbsutter.com/tag/reflection/);
[InfoQ](https://www.infoq.com/news/2025/06/cpp-26-feature-complete)) [P].
Contracts stayed in despite opposition; the final vote was 114 in favour, 12
against and 3 abstentions
([The Register](https://theregister.com/2026/03/31/cplusplus26_approved/)) [S].

**Learn.** Zero-cost abstraction, deterministic destruction (RAII) and
compile-time evaluation (`constexpr`/`consteval`) are the right foundations.
Reflection and contracts entering the standard shows how much demand there is
for typed metaprogramming and machine-checkable specifications.

**Avoid.** Templates are checked only when instantiated. Errors therefore
surface late and far from their cause, and concepts only partly repair that.
Overload resolution and implicit conversions make what a call means depend on
distant declarations. Exceptions split the ecosystem, since many codebases
compile with them disabled. There is no stable ABI for C++ features. Headers
make compilation slow, and modules are adopted slowly. There is usually more
than one way to write the same thing, which works against a canonical form.

**Verdict.** *Adopt* RAII destructors, compile-time evaluation, contracts as a
language feature, portable SIMD value types and typed static reflection. *Adapt*
generics: constrained like concepts, but checked at the definition.
*Reject* instantiation-time checking, exceptions, overloading by type, implicit
conversions and textual inclusion.

### 2.3 Rust

**Status.** Rust 1.97 is current (it is the toolchain in this workspace). The
project adopted the Ferrocene Language Specification as the basis of an official
specification in 2025
([Rust blog](https://blog.rust-lang.org/2025/03/26/adopting-the-fls/)) [P]. The
next-generation borrow checker, "Polonius alpha", was enabled on nightly in
August 2026, with stabilisation targeted for later in the year. Some programs
the original Polonius accepted are still rejected
([Rust blog](https://blog.rust-lang.org/2026/08/04/enabling-polonius-alpha-on-nightly))
[P]. Tree Borrows, an aliasing model for unsafe Rust, won a PLDI 2025
Distinguished Paper award. On the 30,000 most-used crates it rejects 54% fewer
test cases than its predecessor, Stacked Borrows
([PLDI 2025](https://pldi25.sigplan.org/details/pldi-2025-papers/42/Tree-Borrows))
[P]. Rust 1.84 stabilised strict-provenance pointer APIs
([Rust 1.84](https://blog.rust-lang.org/2025/01/09/Rust-1.84.0/)) [P]. Linux
maintainers ended the "Rust experiment" in December 2025
([LWN](https://lwn.net/Articles/1050308/)) [P].

**Learn.**
- Ownership and borrowing give memory safety without a garbage collector.
  `Send`/`Sync` give data-race freedom.
- Algebraic data types, exhaustive pattern matching, and traits with global
  coherence.
- Errors are values (`Result`), with explicit propagation.
- Libraries are layered `core` / `alloc` / `std`, so code can run freestanding.
- `unsafe` is an explicit, searchable boundary.
- MIR is a mid-level IR on which borrow checking is done. Miri is an interpreter
  that detects undefined behaviour.
- Diagnostics are best in class, with machine-applicable fix suggestions in a
  JSON format (`--error-format=json`).
- Strict provenance treats a pointer as more than an integer address. That is
  also what CHERI-style capability hardware needs.

**Avoid.**
- Lifetime annotations, and the borrow checker's false rejections of
  conditional returns, lending iterators and self-referential structs. Rust's
  own roadmap targets these gaps
  ([The Borrow Checker Within](https://rust-lang.github.io/goals/2026/roadmap-borrow-checker-within.html))
  [P].
- Inference inside a function body can flow backwards. The element type of
  `let mut v = Vec::new();` is fixed by later lines, so a partial program cannot
  always be type-checked.
- Token-level macros (`macro_rules!`, procedural macros) generate code that
  tools cannot see until it is expanded.
- Implicit `Deref` coercions and auto-referencing make method resolution
  non-local.
- Compile times are long (LLVM plus monomorphisation).
- Async Rust is complex: `Pin`, function colouring and fragmented executors.
- There is no stable ABI.

**Verdict.** *Adopt* ownership with move semantics, auto-derived thread-safety
properties, ADTs, exhaustive matching, coherent traits, error values, library
layering, the `unsafe` boundary, a MIR-like IR, a Miri-like checking interpreter,
JSON diagnostics with fixes, and pointer provenance. *Adapt* borrowing into
value semantics plus place-named views (§3.3), and inference into local,
forward-only inference. *Reject* token macros, implicit deref coercions and
free lifetime variables.

### 2.4 Zig

**Status.** Zig 0.15 made its own x86-64 backend the default for debug builds,
which made debug compilation about 5× faster
([0.15.1 release notes](https://ziglang.org/download/0.15.1/release-notes.html))
[P]. Zig 0.16.0 (April 2026) made I/O an interface: functions that perform I/O
take an `Io` value from their caller, just as they already took an `Allocator`
([0.16.0 release notes](https://ziglang.org/download/0.16.0/release-notes.html);
[Kelley](https://andrewkelley.me/post/zig-new-async-io-text-version.html)) [P].
Whether this "solves" function colouring is disputed. Critics point out that
the constraint has moved into parameter passing
([LWN](https://lwn.net/Articles/1046084/)) [S]. Zig 0.17.1, the version used in
E1, is installable from PyPI.

**Learn.**
- Compile-time execution (`comptime`) in the same language as run time.
- Allocators, and now I/O, as explicit capabilities passed by the caller.
- No hidden control flow and no hidden allocation.
- Error unions with error return traces; `defer` and `errdefer`.
- Packed structs for exact bit layouts.
- Cross-compilation as a first-class feature.
- A fast own backend for debug builds.
- A bootstrap that needs only a C compiler (§3.5).

**Avoid.**
- Safety checks are build-mode dependent. Illegal behaviour is checked in
  Debug/ReleaseSafe and becomes undefined in ReleaseFast.
- Generics are duck-typed functions over `comptime` types, checked only when
  instantiated.
- **Lazy analysis.** Zig does not analyse declarations nothing references.
  This was observed directly: Zig 0.17.1 emitted an object file from source
  containing a type error in an unreferenced public function, and rejected the
  same error once the function was called
  ([`experiments/obs1-zig-lazy-analysis.sh`](research/experiments/obs1-zig-lazy-analysis.sh))
  [M]. For an AI author that is the wrong default: generated code must be fully
  checked before anyone relies on it.
- Pre-1.0 API churn. The 0.16 I/O change broke large parts of the standard
  library.

**Verdict.** *Adopt* explicit capability passing as a pattern, compile-time
evaluation, error return traces, `defer`/`errdefer`, exact bit layouts, built-in
cross-compilation, and (long term) a fast own debug backend. *Reject* lazy
analysis, instantiation-time generic checking and build-mode-dependent semantics.

### 2.5 Odin

**Status.** Pre-1.0 and used in production, notably by JangaFX. Its design
centres on data-oriented programming and an implicit `context` that carries the
allocator and logger.

**Learn.** Distinct types (zero-cost newtypes). Built-in structure-of-arrays
layouts. Array and matrix programming. Allocators that ordinary code does not
have to thread by hand, which is the directive's requirement too.

**Avoid.** The implicit `context` is hidden state that a reader, human or
model, cannot see at the call site. There is no memory safety.

**Verdict.** *Adapt* the context idea: allocation and I/O should not need
manual threading everywhere, but must stay visible in function signatures as
effects or capabilities (TD-011). *Adopt* distinct types, and structure-of-arrays
layout as a future attribute. *Reject* invisible dynamic context.

### 2.6 Ada and SPARK

**Status.** Ada 2022 is current. SPARK, its formally verifiable subset, has
supported pointer ownership and borrowing since 2020. NVIDIA moved
security-critical firmware from C to SPARK and uses it to prove the absence of
run-time errors
([AdaCore/NVIDIA case study](https://www.adacore.com/uploads/techPapers/222559-adacore-nvidia-case-study-v5.pdf))
[S]. By 2024 it had shipped over a billion RISC-V Falcon controller cores
([AdaCore, Nov 2025](https://www.adacore.com/blog/proving-safety-at-scale-spark-risc-v-and-nvidias-security-strategy))
[S].

**Learn.**
- Range-constrained subtypes, and contracts (`Pre`, `Post`, type invariants)
  designed for automatic proof.
- "Absence of run-time errors" as a practical verification target: no overflow,
  no out-of-bounds access, no division by zero, proved by SMT.
- Representation clauses that fix data layout exactly.
- Restricted, certifiable concurrency profiles (Ravenscar).
- Decades of safety-critical use.

**Avoid.** Verbosity, and a small ecosystem. Proving full functional
correctness takes real effort; proving absence of run-time errors costs much
less.

**Verdict.** *Adopt* refinement-style subtypes, SMT-oriented contracts, absence
of run-time errors as the first verification level, exact representation
control, and restricted concurrency profiles for kernel code.

### 2.7 Swift

**Status.** Swift 6 (2024) made data-race safety the default in its language
mode, and added typed `throws` and generics over non-copyable types. Swift 6.2
(2025) shipped non-escapable `Span` views, whose safety depends on an
experimental `@lifetime` annotation
([Swift forums](https://forums.swift.org/t/experimental-support-for-lifetime-dependencies-in-swift-6-2-and-beyond/78638))
[P]. A third revision of the lifetime-dependency design is under discussion in
2026 ([pitch #3](https://forums.swift.org/t/pitch-3-compile-time-lifetime-dependency-annotations/84968))
[P].

**Learn.**
- Value semantics as the default.
- A mandatory `try` marker at every call that can fail, so failure points are
  visible locally.
- Non-copyable and non-escapable types. A view's lifetime is tied to a named
  source, and Swift chose this deliberately over Rust-style lifetime variables.
- Sendability checking and region-based isolation for data-race freedom.
- Argument labels at call sites.
- Embedded Swift for microcontrollers.

**Avoid.** Reference counting (ARC) as the default memory strategy, with its
unpredictable cost in hot paths. Expression type checking can blow up
combinatorially when overloads and literals mix. Migrating to Swift 6's strict
concurrency was painful enough that 6.2 softened the defaults, a warning about
retrofitting strictness onto an existing ecosystem.

**Verdict.** *Adopt* value semantics, call-site `try`, non-escapable views with
declared dependence, sendability checking and typed errors. Argument labels are
a candidate, to be tested by E2. *Reject* ARC by default and overload-driven
expression inference.

### 2.8 Carbon

**Status.** Experimental. The 2025 objectives were demonstrating C++ interop
and designing memory safety. Version 0.1 cannot ship before the end of 2026, and
1.0 is planned after 2028
([Carbon roadmap](https://docs.carbon-lang.dev/docs/project/roadmap.html)) [P].

**Learn.**
- Every declaration starts with an introducer keyword (`fn`, `var`, `let`,
  `class`), which keeps parsing simple and predictable.
- Operator precedence is a partial order. Mixing operators without a defined
  relationship requires parentheses, which removes a class of misreadings.
- Generics are checked at the definition; templates are a separate, opt-in
  mechanism.
- Carbon's goal of needing no lower-level language matches the directive.

**Avoid.** Nothing to avoid yet. It is unfinished, and its safety model is
still being designed.

**Verdict.** *Adopt* introducer keywords, partial-order precedence and
definition-checked generics.

### 2.9 Jai

**Status.** Closed, invite-only beta. Wikipedia lists release 0.2.026 of
February 2026, and a public release is expected after the author's next game
([Wikipedia](https://en.wikipedia.org/wiki/Jai_(programming_language))) [S]. No
primary source confirming a public compiler release was found as of this
writing.

**Learn.** Compile speed treated as a headline feature. Public demonstrations
show an 80,000-line game compiling in under a second
([report](https://hn.jakechampion.name/reader/https://www.mrphilgames.com/blog/jai-in-2026))
[S]. The compiler is exposed as a library with a message loop that programs can
drive, which is close to what an AI agent needs from a compiler.

**Avoid.** Unrestricted compile-time execution, including I/O, which breaks
deterministic builds and sandboxing. A closed implementation.

**Verdict.** *Adopt* compile speed as a tracked metric and the compiler-as-API
model. *Reject* unrestricted compile-time I/O.

### 2.10 Nim

**Status.** Nim 2.x uses ORC (reference counting with move semantics, plus a
cycle collector) as its default memory management.

**Learn.** Compiling through C gives portability across every platform with a C
compiler. Nim also tracks effects in signatures (`raises` lists and effect tags
such as I/O) in a production language, a useful precedent for TD-011.

**Avoid.** Identifiers compare equal regardless of case (except the first
letter) and underscores, so there is no canonical spelling of a name. Untyped
templates and macros defeat tooling.

**Verdict.** *Adopt* the effect-tracking precedent, and a C backend as a
possible portability path (deferred). *Reject* style-insensitive identifiers and
untyped macros.

### 2.11 Chapel

**Status.** Chapel 2.x, developed by HPE for productive parallel programming at
scale.

**Learn.** Locality is a first-class concept (locales), which matters for NUMA
and a future multi-core kernel. Data-parallel `forall` loops have defined
iterator semantics, and task constructs (`begin`, `cobegin`, `coforall`,
`sync`) are structured.

**Avoid.** A mandatory tasking and communication runtime.

**Verdict.** *Adopt* data-parallel loops with explicit iteration semantics and
structured task constructs. *Defer* explicit locality to post-1.0. *Reject* a
mandatory runtime.

### 2.12 Haskell

**Learn.** Type classes, the origin of traits. Tracking purity in types.
Property-based testing, which started with QuickCheck. GADTs. GHC's
`LinearTypes` extension shows linearity can be added to a mature language, but
only awkwardly and with limited uptake.

**Avoid.** Lazy evaluation, whose time and space behaviour is hard to predict
and wrong for kernels. A mandatory garbage collector and runtime system. Global
type inference, whose errors appear far from their cause.

**Verdict.** *Adopt* traits from type classes, purity tracking (through
effects) and property-based testing. *Reject* laziness, global inference and a
mandatory GC.

### 2.13 OCaml and OxCaml

**Status.** OCaml 5 added multicore and effect handlers. Jane Street
open-sourced OxCaml in July 2025. It adds *modes*: properties of a value that
are separate from its type, covering locality (stack allocation), uniqueness,
affinity and linearity, portability and contention. The portability and
contention modes give data-race freedom
([POPL 2025](https://popl25.sigplan.org/details/POPL-2025-popl-research-papers/23/Data-Race-Freedom-la-Mode);
[Jane Street](https://blog.janestreet.com/oxidizing-ocaml-parallelism/)) [P].

**Learn.** A fast native compiler with predictable performance. The ML module
system, with explicit signatures and functors, is the strongest modularity
design surveyed. OxCaml shows that ownership-like guarantees can be layered as
orthogonal qualifiers, with inference and backward compatibility.

**Avoid.** A mandatory GC. OCaml 5's effects are not tracked in types. OCaml
is also a warning: agents spent significantly more tokens on OCaml than on
Python with every model tested (§5.3). Any less-common language, Opoka
included, starts there.

**Verdict.** *Adopt* modes as orthogonal qualifiers (Opoka's parameter
conventions are modes) and explicit module interfaces. *Defer* effect handlers.

### 2.14 Assembly: x86-64 and AArch64

x86-64 has variable-length instructions (1 to 15 bytes), a strongly ordered
memory model (TSO), several generations of SIMD extensions, and a large
privileged architecture: rings, paging, model-specific registers, interrupt
controllers. AArch64 has fixed 32-bit instructions, a weakly ordered memory
model with acquire/release instructions and LSE atomics, NEON/SVE/SME vector
extensions, and exception levels EL0 to EL3.

A language that wants to replace assembly in an operating system must express,
safely where it can and inside `unsafe` where it cannot:
- typed intrinsics for special instructions;
- structured inline assembly with explicit operands, constraints and clobbers
  (Rust's `asm!` is the model);
- naked functions and custom calling conventions;
- volatile and memory-mapped I/O access;
- fences, cache maintenance and barriers;
- interrupt entry and exit;
- target-feature gating.

**Verdict.** This list is Opoka's lower bound on expressiveness. Anything an
assembler can do, Opoka must be able to do inside an `unsafe` boundary. Typed
intrinsics are preferred over inline assembly, because they can be checked.

### 2.15 LLVM IR

LLVM IR is a typed SSA form (with opaque pointers since LLVM 15) carrying rich
metadata: aliasing, ranges, `noalias`. It has textual and binary forms, a huge
optimisation pipeline and many targets. Its undefined-behaviour model (`undef`,
`poison`, `freeze`) is notoriously subtle. Translation validation with Alive2
found many miscompilations rooted in it (Lopes et al., PLDI 2021) [P]. LLVM's
C++ API changes with every release, and only the C API is reasonably stable.
This workspace has LLVM 18 shared libraries but no development headers, so an
LLVM backend could not be built here without installing them [M].

**Verdict.** Use LLVM as a backend for optimised release builds. Do not use it
as Opoka's own IR. *Adopt* textual IR with check-style tests. *Avoid* an
`undef`/`poison`-style semantics: safe Opoka has fully defined behaviour, and
unsafe operations carry a small, explicitly formalised set of preconditions.

### 2.16 MLIR

MLIR is a framework for multi-level IRs. Operations can contain regions, are
grouped into extensible dialects, are verified per operation, and are lowered
progressively. Flang, Mojo, IREE, Triton, CIRCT and ClangIR use it.

**Verdict.** *Adopt* its ideas: operations with regions, structured
control-flow operations at the high level, dialect-style layering, a verifier
per operation, and progressive lowering. *Do not depend on MLIR itself* in
Phase 4. It would bring a large C++ build dependency and API churn for
capabilities Opoka does not yet need. Revisit if GPU or accelerator targets
become a goal; Mojo shows MLIR's strength there.

### 2.17 WebAssembly

**Status.** WebAssembly 3.0 became the live standard in September 2025. It
adds 64-bit memories, multiple memories, garbage-collected structs and arrays,
native exception handling, tail calls, relaxed SIMD and a deterministic profile.
Its specification is now generated with the SpecTec toolchain
([webassembly.org](https://webassembly.org/news/2025-09-17-wasm-3.0/)) [P].

**Learn.** WebAssembly was designed to be validated first. Structured control
flow allows validation in a single pass, and its semantics is formally
specified and mechanised. Generating the specification from a single
machine-readable source is directly relevant: Opoka's grammar and typing rules
should live in machine-readable form. Parsers, constrained-decoding grammars,
documentation and conformance tests would then be derived from one source,
small enough for a model to read in context.

**Verdict.** *Adopt* validation-first IR design and a machine-readable
specification. Target WebAssembly as a backend later (Phase 7).

### 2.18 Other systems reviewed

| System | Key idea | Status | Lesson for Opoka |
|---|---|---|---|
| **Hylo** | Mutable value semantics: no references in the surface language, only parameter conventions. Safety and data-race freedom come from independence of values. | Research stage ([hylo-lang.org](https://github.com/hylo-lang/hylo-lang.github.io/blob/main/index.md)) [P] | Most code needs no lifetime annotations. Graph-shaped data must be expressed with indices or handles. |
| **Vale** | Generational references: run-time checked handles, plus regions that remove checks. | Experimental. Reported overhead is 2–10.84% on a single benchmark program ([vale.dev](https://vale.dev/blog/zero-cost-borrowing-regions-overview)) [S] | A possible opt-in library pattern for graphs. Not a default, because the cost is at run time. |
| **Austral** | Strict linear types and capability-based security. The rules fit on one page, and the checker is about 600 lines of OCaml ([Borretti](https://borretti.me/article/how-australs-linear-type-checker-works)) [P]. | Research stage | Linear resources can have a tiny checker. Strict linearity everywhere is onerous, so make it opt-in. |
| **Koka** | Row-polymorphic effect types, effect handlers, Perceus reference counting with in-place reuse (Reinking et al., PLDI 2021) [P]. | Research language | Effect polymorphism is workable. Handlers are deferred. |
| **Lean 4, Idris 2** | Dependent types. Idris 2 is based on quantitative type theory (quantities 0, 1 and many). Lean compiles via C, using reference counting with destructive updates. | Mature (Lean), research (Idris) | Full dependent types are out of scope for v1. Compile-time-value generics and refinement contracts cover the systems-level needs. |
| **Pony** | Reference capabilities (`iso`, `trn`, `ref`, `val`, `box`, `tag`) for lock-free data-race freedom. | Niche production use | Capabilities on references work, but six of them is a lot to learn. Opoka gets the same guarantee more cheaply from value semantics. |
| **Unison** | Definitions identified by a 512-bit SHA3 hash of their name-free syntax tree. Names are metadata, renames are free and caching is perfect ([Unison docs](https://unison-lang.org/docs/language-reference/hashes)) [P]. | Production use, small community | Content hashes for caching and change detection. Do *not* make hashes the identity: Git, files and diff tools must keep working. |
| **Mojo** | Python-shaped syntax on MLIR, with ownership via a transfer sigil and explicit copies. Version 1.0 shipped in August 2026 and the compiler was open-sourced days later ([Modular](https://modular.com/blog/mojo-open-source)) [P]. | 1.0 | Explicit copies and moves at call sites. MLIR for heterogeneous hardware. |
| **Dafny, Verus, F\*** | Verification-oriented languages and frameworks (§3.4). | Active research and industry use | Automatic SMT verification is the AI-friendly end of the spectrum. |
| **Cyclone** (historical) | Region-based safe C (Grossman et al., PLDI 2002) [P]. | Retired; influenced Rust | Regions alone are not enough ergonomically. |
| **CHERI** | Hardware capabilities: pointers carry bounds and permissions. | Prototype hardware (Morello, CHERIoT) | A provenance-aware pointer model keeps Opoka portable to capability hardware. |

---

## 3. Cross-cutting topics

### 3.1 Intermediate representation design

| Form | Used by | Strengths | Weaknesses |
|---|---|---|---|
| SSA with φ-nodes | LLVM, GCC | Mature theory and tooling | φ-nodes complicate transformations and must be kept in sync with predecessor lists |
| SSA with block arguments | MLIR, Cranelift, Swift SIL | Same power as φ-nodes. Edges carry values explicitly, so transformations stay local | Slightly less familiar |
| Sea of Nodes | HotSpot C2, V8 TurboFan | Control and data in one graph; optimisations compose | V8 replaced it with a CFG IR (Turboshaft) for maintainability and performance ([V8 blog](https://v8.dev/blog/leaving-the-sea-of-nodes)) [P] |
| RVSDG | Research compilers | Regions make dependencies explicit; good for whole-program work | Few production uses |
| E-graphs and acyclic e-graphs | egg (POPL 2021), Cranelift since 2022 | Solve pass-ordering problems; rewrite rules are declarative and checkable | Extraction is NP-hard in general. Cranelift's acyclic variant makes it practical in production ([Fallin, 2026](https://www.cfallin.org/blog/2026/04/09/aegraph)) [P] |
| Structured control flow | WebAssembly, MLIR `scf` | Single-pass validation; easy to verify | Needs lowering for arbitrary control flow |

**Conclusion [J].** Opoka's mid- and low-level IRs should be SSA control-flow
graphs with block arguments, validated after every pass. The level above them
should keep structured control flow, as Opoka source and WebAssembly do. Local
algebraic optimisation should use an acyclic e-graph rewrite engine whose rules
are declarative and can be checked by SMT (§4.4). Sea of Nodes is rejected on
V8's evidence.

### 3.2 Type systems

**Dependent types.** Full dependent types (Lean, Idris, Agda) make type
checking require evaluation, rule out complete inference and slow compilation.
The systems-level uses, such as array lengths, bit widths and register layouts,
are covered by generics over compile-time values (Rust const generics, Zig
`comptime` parameters). Value constraints are covered by refinement predicates
in contracts, checked by SMT when verification is on. *Decision input:* no full
dependent types in v1 (TD-007).

**Linear, affine, uniqueness and modes.**
- Rust is affine: values may be dropped, but not used twice.
- Austral is strictly linear: every value must be used exactly once.
- Idris 2's quantitative type theory adds quantities to a dependent type
  system.
- Haskell's `LinearTypes` adds linear arrows.
- OxCaml's modes put locality, uniqueness and linearity on an axis separate from
  types.

*Decision input:* affine by default (values may be dropped and run their
destructor), opt-in linear types for resources that must be consumed explicitly
(page frames, DMA buffers, lock tokens), and parameter modes as qualifiers
(TD-010).

**Effect systems.** Effects in signatures have been tried in many forms:
- Koka: row-polymorphic effect types.
- Nim: `raises` lists and effect tags.
- Java checked exceptions: a cautionary tale for higher-order code.
- Swift: typed `throws`.
- Zig: error sets, plus explicit `Io` and `Allocator` capabilities.
- OCaml 5: untyped effect handlers.

The lesson from Java is that an effect system without effect polymorphism makes
higher-order functions unusable. Zig's experience shows explicit capabilities
are tolerable in practice. *Decision input:* a small fixed set of effects,
polymorphism for higher-order functions, and nothing at run time (TD-011).

**Generics.** The options:
- Monomorphisation (C++, Rust): fast code, larger binaries, slower builds.
- Dictionary passing (Haskell, unspecialised Swift): smaller code, slower calls.
- Instantiation-checked templates (C++, Zig): flexible, but errors appear late.
- Definition-checked constrained generics (Rust traits, Swift protocols, Carbon
  checked generics): errors appear at the definition, and a generic function
  can be checked on its own.

*Decision input:* definition-checked traits, monomorphisation by default,
explicit dynamic dispatch when wanted (TD-007).

**Inference.** Hindley–Milner inference across a whole program makes the type
of an early expression depend on later code. Local, bidirectional inference
keeps each binding's type determined by the code before it, which is what
type-constrained decoding needs (§5.4). *Decision input:* explicit signatures,
local forward-only inference (TD-007).

### 3.3 Ownership and borrow checking

Rust's checking has grown in stages:
- a lexical checker;
- non-lexical lifetimes (NLL), stable since 2018–2019, with the old checker's
  migrate mode removed in 2022;
- Polonius alpha, on nightly in August 2026 [P].

The aliasing model for unsafe code went from Stacked Borrows (POPL 2020) to
Tree Borrows (PLDI 2025) [P]. Rust's 2026 roadmap aims at "view types" (borrowing
disjoint fields), place-based lifetimes (naming the place borrowed from, such as
`'self.text`) and internal references
([roadmap](https://goals.rust-lang.org/2026/roadmap-borrow-checker-within.html))
[P]. Swift took a different path and declares which parameter a view depends
on. Hylo avoids references entirely.

| Approach | Annotation burden | Expressiveness | Run-time cost | Checker complexity | Checkable one function at a time | Examples |
|---|---|---|---|---|---|---|
| Tracing GC | None | Highest | Pauses and memory overhead | n/a | Yes | Go, Java, OCaml |
| Reference counting (with reuse) | None | High; cycles leak without a collector | Count updates; less predictable | Low | Yes | Swift ARC, Nim ORC, Koka, Lean |
| Rust borrows | Lifetimes in signatures when elision fails | Very high | None | Very high | Mostly; errors can be hard to localise | Rust |
| Mutable value semantics | Parameter conventions only | Medium; no stored references, graphs use indices | None, plus some copies | Low to medium (an exclusivity check) | Yes | Hylo; Swift in part |
| Value semantics plus non-escapable views | A dependence clause on functions that return views | High: slices, iterators, parsers over borrowed input | None | Medium | Yes | Swift 6.2 `Span`; proposed for Opoka |
| Strict linear types | Threading resources through returns | Medium | None | Very low (about 600 lines) | Yes | Austral |
| Generational references | None | Very high; aliasing allowed | 2–11% reported | Medium | Yes | Vale |
| Modes | Mostly inferred | High | None | Medium | Partly; relies on inference | OxCaml |

**Conclusion [J].** For an AI author, checking one function at a time and
having few annotations matter more than maximal expressiveness. Value semantics
plus non-escapable views with declared dependence is the best fit, with opt-in
linear types for resources and `unsafe` raw pointers for the rest. It matches
where both Swift and Rust are heading. It is not yet proven at kernel scale,
which is hypothesis H3, tested by E4 (§8).

### 3.4 Formal verification

- **SPARK** proves absence of run-time errors with SMT solvers; NVIDIA uses it
  for firmware (§2.6).
- **Dafny, Verus and F\*/Low\*** verify programs against contracts.
  Verification-oriented languages and frameworks such as these produced the
  HACL\* verified cryptography library.
- **CompCert** is a C compiler proved correct in Coq (Leroy, CACM 2009). When
  Csmith random testing found hundreds of wrong-code bugs in GCC and LLVM, it
  found none in CompCert's verified middle end (Yang et al., PLDI 2011) [P].
  **CakeML** is a verified ML compiler, and **seL4** a verified microkernel.
- **Alive2** checks LLVM optimisations by translation validation (Lopes et al.,
  PLDI 2021) [P].

For AI authors the evidence is now direct. On a benchmark of 12,504
specifications, off-the-shelf models produced verified code 82% of the time in
Dafny, 44% in Verus and 27% in Lean. The same study reports Dafny verification
success rising from 68% to 96% within a year
([vericoding benchmark](https://arxiv.org/abs/2509.22908v1)) [P]. A second
benchmark used identical contracts for classical algorithms. A frontier model
succeeded 40.3% of the time in Dafny, 24.7% in Verus and 7.8% in Lean. The
authors attribute the gap to language design: Dafny lets models concentrate on
logic, while Verus and Lean trap them in syntax and proof mechanics
([AlgoVeri](https://arxiv.org/html/2602.09464v2)) [P].

**Conclusion [J].** Verification should come in tiers:
1. Types, ownership and effects: always on.
2. Contracts checked at run time: on by default in debug builds.
3. SMT-discharged contracts proving absence of run-time errors: opt-in per
   module, after Phase 11.
4. Full functional proofs: deferred, perhaps by export to an external prover.

The contract language must be designed for SMT automation from the start.

### 3.5 Bootstrapping and reproducibility

Rust began with an OCaml prototype, became self-hosting in 2011, and builds each
stage with the previous beta. Go 1.5 (2015) removed its C toolchain by
machine-translating C to Go. Zig retired its 80,000-line C++ implementation in
2022. It now checks in a WebAssembly build of its compiler with only the C
backend enabled, plus a 4,000-line WebAssembly-to-C translator (against about
60,000 lines for a general-purpose one), so bootstrapping needs only a C
compiler
([Zig](https://ziglang.org/news/goodbye-cpp/)) [P]. That process is still in use
in 2026, as Zig's `bootstrap.c` shows [P]. Diverse double-compiling (Wheeler,
2009) detects a compromised compiler binary. It compiles the compiler's source
with two independent compilers and checks that the results agree.

**Conclusion [J].** Keep the Rust implementation permanently, as bootstrap root,
reference oracle and recovery path (the directive requires this). A self-hosted
compiler counts as done only when stage 2 and stage 3 builds are bit-identical,
and when a diverse double-compile against the Rust build agrees. A C backend
would later allow a C-compiler-only bootstrap, as Zig has; deferred (TD-015).

### 3.6 Concurrency

The models surveyed:
- shared memory with locks;
- Rust's `Send`/`Sync`;
- Swift 6's actors, `Sendable` and region-based isolation;
- Pony's reference capabilities;
- OxCaml's portability and contention modes;
- Chapel's structured data and task parallelism.

Structured concurrency ties a task's lifetime to a lexical scope, so tasks
cannot leak (N. J. Smith, 2018). Swift task groups, Java's `StructuredTaskScope`
and Kotlin coroutine scopes now do this. Function colouring (Nystrom, 2015)
remains the cost of async/await. Zig 0.16's caller-provided `Io` is the newest
response to it (§2.4). Memory orderings follow C++11/C11 (Boehm and Adve, PLDI
2008), and RC11 repaired that model's known defects (Lahav et al., PLDI 2017).

**Conclusion [J].**
- Data-race freedom by typing, which value semantics gives cheaply: values are
  independent unless explicitly shared through synchronised types.
- Structured concurrency by default; detached tasks need an explicit opt-in.
- `async` as an effect, compiled to stackless state machines with no built-in
  runtime.
- Atomics with explicit orderings; the formal memory model is based on RC11
  (TD-013).

### 3.7 Error handling

| Model | Examples | Assessment |
|---|---|---|
| Exceptions | C++, Java, Ada | Invisible control flow. Unwinding cost and complexity. Disabled in many systems codebases. |
| Checked exceptions | Java | Visible, but compose badly with higher-order code (no effect polymorphism). |
| Result values with explicit propagation | Rust, Haskell | Visible and composable. A `?` is easy to miss when reading. |
| Error unions with traces | Zig | Visible. Cheap error-return traces help debugging. Inferred error sets weaken modularity. |
| Typed throws with call-site `try` | Swift 6 | Visible at both declaration and call site. |
| Return codes and `errno` | C | Easy to ignore. Untyped. |
| Panic or abort | Rust, Go | For bugs, not expected failures. |

**Conclusion [J].** A typed error channel in every signature (`fails E`), a
mandatory marker at every call that can fail, errors as ordinary values with no
unwinding, error-return traces in debug builds, and panics kept separate as a
tracked `trap` effect that aborts by default (TD-012).

### 3.8 Evidence on memory safety

Google reports that in 2025 memory-safety bugs fell below 20% of Android's
vulnerabilities for the first time. It also reports roughly a 1000× lower
memory-safety vulnerability density in Rust than in Android's C and C++. Rust
changes had a 4× lower rollback rate and spent 25% less time in review
([Google, Nov 2025](https://blog.google/security/rust-in-android-move-fast-fix-things/))
[P, for Google's own data]. In the Linux kernel, about two-thirds of
vulnerabilities were attributed to memory safety in 2019. Kernel maintainers
ended the Rust experiment in December 2025 because Rust had become a core part
of the kernel ([LWN](https://lwn.net/Articles/1050308/)) [P]. Memory safety
without a garbage collector is therefore not speculative. It is the measured
state of practice, and Opoka must at least match it.

---

## 4. Compiler construction evidence

### 4.1 Backends

- A CGO 2024 study measured JIT backends for database queries. Cranelift
  produced code comparable to *unoptimised* LLVM and compiled only 20–35%
  faster. A single-pass compiler compiled 16× faster than Cranelift
  ([Engelke et al.](https://home.cit.tum.de/~engelke/pubs/2403-cgo.pdf)) [P].
- Rust's Cranelift backend measured incremental builds of a large application
  (Zed) in February 2026. It was 5% faster than LLVM without debug info and 12%
  faster with line tables
  ([Rust project goal](https://goals.rust-lang.org/2026/improve-cg_clif-performance.html))
  [P].
- Zig's own x86 backend made debug builds 5× faster than its LLVM path (§2.4)
  [P].
- Cranelift targets x86-64, AArch64, RISC-V 64 and s390x, and is written in
  Rust. Its maintainers say a small team will not reach parity with LLVM's
  decades of optimisation work
  ([Cranelift Zulip](https://bytecodealliance.github.io/zulip-archive/stream/217117-cranelift/topic/Does.20cranelift.20aim.20to.20be.20optimizing.20compiler.20backend.3F.html))
  [A, from the maintainers].

**Conclusion [J].** Cranelift is the right *first* native backend. It is a pure
Rust dependency, it targets both required architectures, it is designed with
verification in mind, and this workspace has no LLVM headers. It is not a
performance answer. Optimised builds need LLVM, and comparisons with C, C++,
Rust and Zig must use it (Phase 12). An own backend is justified only by
measured compile-time or control needs, which is Zig's lesson (TD-015).

### 4.2 Incremental and query-based compilation

rust-analyzer's `salsa` framework computes compiler results as memoised queries
over inputs and recomputes only what changed. Unison caches by content hash
(§2.18). Zig's 0.14 and 0.15 releases centred on incremental compilation and a
fast backend for the edit-compile-debug loop [P]. *Decision input:* design the
compiler's phases as pure functions of explicit inputs from the start, cached
per declaration and keyed by content hash (TD-018).

### 4.3 Diagnostics

`rustc` emits structured JSON diagnostics with spans, child notes and
suggestions graded by applicability; "machine applicable" fixes can be applied
without review. SARIF is an OASIS standard for interchanging static-analysis
results. The Language Server Protocol carries diagnostics and code actions to
editors. ChatLSP extends LSP for AI clients (§5.5). *Decision input:* one
structured diagnostic object per problem, with a stable code, rendered as JSON,
SARIF, LSP and human text from the same source (TD-019).

### 4.4 Optimisation, machine learning and verified rewrites

MLGO put a learned policy into a production LLVM pass for the first time. Its
inline-for-size model cut code size by up to 7% against `-Oz`
([Trofin et al.](https://arxiv.org/abs/2101.04808v1)) [P], and it was later
applied to register allocation and deployed
([Google Research](https://www.research.google/blog/mlgo-a-machine-learning-framework-for-compiler-optimization/))
[P]. The model only chooses among transformations the compiler already
implements correctly, so a bad choice can cost performance but never
correctness. Cranelift writes its instruction selection and mid-end rules in a
DSL, ISLE. Its lowering rules have been checked with SMT (VanHattum et al.,
ASPLOS 2024) [P].

**Conclusion [J].** The directive requires that AI never introduce an
optimisation without validating it. The architecture that satisfies this is:
- AI may choose policies: inlining, unrolling, pass order, rule priorities.
- Every transformation is either a rewrite rule proved by SMT once, or checked
  per instance by translation validation.

In short, "AI may choose; the compiler must prove" (TD-026, DESIGN_PHILOSOPHY
P13).

---

## 5. AI-oriented language design

### 5.1 The zero-training-data problem

Models are best at what they have seen most. Code quality varies sharply by
language and follows each language's share of the training data. Racket and
OCaml lag well behind Python and JavaScript, and models fine-tuned on their own
synthetic output did *not* improve on low-resource languages, because their
output there was poor. Validated translation from high-resource languages did
help ([MultiPL-T, OOPSLA 2024](https://arxiv.org/html/2308.09895v6)) [P].

For languages with almost no training data the picture is starker.
- EsoLang-Bench (ICLR 2026): frontier models that score 85–95% on standard
  benchmarks scored 0–11% on esoteric languages. Few-shot prompting gave no
  statistically significant improvement, and the authors conclude that
  in-context learning mostly activates training priors rather than teaching
  anything new. Agents using interpreter feedback loops did 2–3× better
  ([EsoLang-Bench](https://www.iclr.cc/virtual/2026/10014655)) [P].
- A NeurIPS 2025 study found models could produce *some* correct code in
  esoteric languages given documentation and sparse examples, still far below
  mainstream languages
  ([NeurIPS 2025](https://neurips.cc/virtual/2025/122346)) [P].
- Huawei's Cangjie, a modern general-purpose language with little public code,
  now needs its own contamination-free benchmark
  ([CangjieBench](https://arxiv.org/html/2603.14501v1)) [P].

**Implication [J].** Opoka is, by construction, a zero-data language on the day
it is released. The directive's freedom to make syntax "extremely
unconventional" is therefore a trap: every departure from patterns models
already know is paid for in reliability. Opoka's notation has to be learnable
from priors plus a compact specification. Its toolchain has to supply the
feedback loop that the esoteric-language studies found to be the strongest
lever. Later, Opoka can generate its own validated training corpus, as MultiPL-T
did, by translating tested programs from other languages and keeping only those
that pass. That depends on the compiler and interpreter existing first.

### 5.2 Is conventional source text the best representation?

The directive asks whether AI-generated programs should be text at all. The
evidence says: text at the boundary with the model, and structure everywhere
else.

- **Models are text models.** Every structured representation must be
  serialised to tokens to reach a model, so the real question is *which*
  serialisation.
- **JSON-wrapped code is worse code.** Aider's benchmark found every model
  tested scored lower when returning code inside JSON than as plain text. For
  example, one model fell from 60.5% to 54.1% and another from 60.6% to 51.1%,
  largely from escaping errors
  ([Aider](https://aider.chat/2024/08/14/code-in-json.html);
  [Willison](https://simonwillison.net/2024/Aug/16/llms-are-bad-at-returning-code-in-json))
  [P]/[S]. OpenAI's GPT-5 added "custom tools" that accept free-form text
  constrained by a grammar, avoiding JSON escaping for code-like payloads
  ([OpenAI cookbook](https://developers.openai.com/cookbook/examples/gpt-5/gpt-5_new_params_and_tools))
  [P].
- **Explicit ASTs are expensive.** In E1 the same program cost 2× (AST as an
  S-expression) to 11× (pretty JSON objects) the tokens of Rust. It also
  produced runs of up to 16 consecutive closing delimiters, against 2 for Rust
  [M].
- **Long runs of closers are a known failure point.** Practitioners report
  models miscounting closing parentheses in Lisp dialects often enough that
  paren-checking tools have been built for coding agents
  ([issue report](https://claudeissues.com/issue/9154-bug-frequent-parenthesis-errors-in-lisp-code-generation);
  [agent-lisp-paren-aid](https://zenn.dev/kiyoka/articles/coding-agent-3)) [A].
  Others report that frontier models recover from these errors quickly
  ([discussion](https://hn.svelte.dev/item/47645468)) [A]. The evidence is
  anecdotal either way, but it points in the same direction as E1's closer-run
  measurement.
- **Structure still matters inside the compiler.** Analyses, edits, caching
  and verification all want a typed tree or graph with stable identities. They
  are not a reason to make the *model* write one.

**Conclusion [J].** Opoka is text-first at the model boundary and graph-first
inside the compiler. There is one canonical textual form (OP-Text). It maps
losslessly to and from the semantic tree (OP-Tree), and binary and JSON
projections serve tools. Code bodies cross the model boundary only as OP-Text
(TD-002).

### 5.3 Token economy

The directive allows "compressed" syntax. The evidence bounds what compression
can buy.
- E1: the best compression found, meaningless ASCII sigils, saved 29%. Unicode
  symbols saved nothing [M].
- SimPy, a token-oriented grammar for Python, cut tokens by 13.5% (CodeLlama)
  and 10.4% (GPT-4) while keeping task performance, after the models were
  adapted to it ([ISSTA 2024](https://arxiv.org/abs/2404.16333v2)) [P].
- Only about a quarter (25.5%) of GPT-4 tokens in Python code are syntax
  elements. The rest are identifiers, literals and the like, which syntax
  design cannot shrink ([Token Sugar](https://www.arxiv.org/pdf/2512.08266))
  [P].
- Against that, agents working in OCaml spent 1.28× to 1.69× the tokens they
  spent in Python at matched difficulty, a significant penalty for all five
  models tested. The extra went to compile-fix cycles, to revising solutions
  that already passed, and to prototyping in Python first. Rust, the existing
  language closest to Opoka's safety model, was also significantly more
  expensive than Python for four of the five models (1.16× to 1.57×)
  ([Wu, Anderson and Guha, 2026](https://arxiv.org/pdf/2607.22807), Tables 2
  and 5;
  [LMPL 2026](https://conf.researchr.org/details/splash-issta-2026/lmpl-2026-papers/13/The-Best-Programming-Language-for-Tokenmaxxing-An-Investigation-of-Coding-Agent-Beha))
  [P]. A strict compiler moves errors from run time to compile time, and
  without good diagnostics that shows up as more compile-fix iterations.

**Conclusion [J].** For an unfamiliar language, the dominant cost is failed
attempts, not characters. A syntax that is 20% shorter but raises the failure
rate is a net loss. Opoka optimises in this order: (1) first-attempt validity,
(2) repair-loop length, (3) token count. Measured token cost is used only to
choose between options that are equal on (1) and (2) (DESIGN_PHILOSOPHY P3).

### 5.4 Constrained decoding

Grammar-constrained decoding limits a model to tokens that keep its output in
a formal grammar. It is available in a major commercial API (GPT-5 custom tools
accept Lark context-free grammars, §5.2) and in open inference engines. The
open engines include SynCode, which reports large reductions in syntax errors
for Python and Go
([SynCode](https://par.nsf.gov/servlets/purl/10633733)) [P].

Type-constrained decoding goes further. In the PLDI 2025 study, 94% of
compilation errors in LLM-generated TypeScript came from failed type checks.
Constraining decoding with a prefix automaton built from the type system cut
compilation errors by more than half and improved functional correctness across
models from 2B to over 30B parameters
([Mündler et al., PLDI 2025](https://arxiv.org/pdf/2504.09246v2.pdf);
[PLDI listing](https://pldi25.sigplan.org/details/pldi-2025-papers/25/)) [P].
The method works only where a partial program can be type-checked. The authors
had to solve type inhabitation, which is PSPACE-complete even for the simply
typed lambda calculus, to know whether a well-typed completion still exists.

**Implications for Opoka [J].**
- The grammar must be context-free with a lexer that needs no feedback from the
  parser. No significant indentation, and no context-dependent tokens such as
  `<` meaning both "less than" and "generic argument". It must be published in
  standard machine-readable formats (EBNF, Lark, GBNF).
- Typing must be *prefix-checkable*: given the signatures in scope, every
  prefix of a function body determines the types of everything bound so far.
  That means explicit signatures, no backward inference, and no
  overload-resolution search.
- The compiler should export each declaration's signature environment so that
  decoders, AI agents or tools, can check while they generate.

### 5.5 Typed holes and partial programs

Hazel's typed holes give every incomplete program a meaningful type. The
OOPSLA 2024 study gave a model the expected type and bindings at a hole, taken
from the language server, and completions improved. Without type definitions,
models such as GPT-4 frequently invented types and syntax
([Blinn et al.](https://arxiv.org/abs/2409.00921?context=cs)) [P]. The authors
propose ChatLSP, an extension of the Language Server Protocol for AI clients,
under the slogan that AIs need IDEs too.

**Implication [J].** Holes are OP-Text syntax, not an editor feature. A program
with holes is a valid input to every analysis. The compiler reports each hole's
expected type, effects and in-scope names, and the interpreter can run a
program until it reaches one. That supports a generation style of signatures
first, then bodies, filling holes one at a time (TD-020).

### 5.6 Editing programs

Aider found simple, text-like edit formats work best. Asking for unified diffs
made GPT-4 Turbo three times less prone to leaving placeholder code
([Aider](https://aider.chat/docs/unified-diffs.html)) [S]. RustAssistant had the
model return a compact changelog format that the tool applied mechanically
([Microsoft Research](https://www.microsoft.com/en-us/research/?p=1132236)) [P].

**Implication [J].** Opoka's edit protocol addresses *declarations by path*
(for example `geometry::area`) and nodes by stable path within a declaration.
Payloads are OP-Text fragments in a plain-text envelope, never JSON-escaped
code. "Replace this declaration with this text" is always available. It is as
robust as rewriting a whole file but much smaller, because every declaration
can be parsed and checked on its own (TD-006).

### 5.7 Dependency graphs and content addressing

Unison shows what exact dependency tracking buys: free renames, perfect test
caching and no rebuilds of unchanged definitions (§2.18). Query-based compilers
recompute only what changed (§4.2). Both need dependencies to be *statically
exact*. That rules out glob imports (which name nothing in particular),
token-level macros (which create names at expansion time) and dynamic name
lookup.

**Implication [J].** Every reference in Opoka resolves statically to one
declaration. Each declaration's dependency set is computable from its text,
which gives the compiler incremental reuse and the AI exact impact analysis
("what breaks if I change this signature?").

### 5.8 Compiler feedback and repair loops

RustAssistant fixed about 74% of real-world Rust compile errors, and 92.6% of
its micro-benchmarks, by iterating between GPT-4 and the compiler
([arXiv](https://arxiv.org/abs/2308.05177v1)) [P]. EsoLang-Bench's strongest
results came from interpreter feedback (§5.1). The OCaml token penalty came
mostly from agents thrashing against unfamiliar compiler errors (§5.3).

**Implication [J].** For an AI author, diagnostics *are* the user interface.
Each diagnostic needs:
- a stable code;
- the exact node it concerns;
- expected versus found;
- the minimal relevant context;
- a fix expressed as an edit, graded by whether it is safe to apply
  automatically.

A model's repair loop is only as fast as the compiler, so checking a single
declaration has to be fast (H7).

### 5.9 Language confusion and false friends

A study of about 75,000 programs across 16 languages found that every model
tested sometimes writes in the wrong language, and that syntactic similarity
between languages is a major factor. Models drift toward the language in which
they can produce syntactically valid code
([Moumoula et al.](https://arxiv.org/abs/2503.13620v2)) [P].

**Implication [J].** Familiarity is a double-edged sword. Opoka should reuse
familiar spellings (`fn`, `struct`, `enum`, `match`, `let`, `if`, `for`, `i32`)
where its meaning is the same, so models can draw on what they already know.
Where its meaning differs, it should use a deliberately *different* spelling, so
the model's priors do not quietly import another language's semantics. Examples
are parameter modes rather than `&`/`&mut`, the error channel, effects and
unsafe justifications. That is the "no false friends" principle (P11).

### 5.10 AI-assisted optimisation

Covered in §4.4. Learned policies are safe when they choose among verified
transformations. A learned policy must never write a transformation that has
not been checked.

### 5.11 AI and verification

Covered in §3.4. Verification that SMT solvers can discharge automatically is
the form models handle best. Manual proof construction is the form they handle
worst.

### 5.12 Other "AI-native" language efforts

Several recent projects describe themselves as languages for AI rather than
for humans:
- Synapse (S-expressions with a graph representation);
- SPELL (a JSON dataflow format);
- ll-lang (a statically typed functional language optimised for tokens);
- AILang and AIL;
- Erik Meijer's Universalis, a language meant to be read by domain experts and
  written by machines
  ([ACM Queue](https://queue.acm.org/detail.cfm?id=3746223)) [P].

Their published descriptions make the case by design argument. Some claim
first-try correctness; this research found no controlled, multi-model
comparison of generation reliability for any of them. SimPy (§5.3) is the
peer-reviewed exception, and its gains are modest. **Lesson:** Opoka must not
repeat untested claims. Its AI-native properties are hypotheses until E2-style
experiments across several model families confirm them (§8).

### 5.13 What "AI-native" means for Opoka

Taken together, the evidence gives a concrete definition. Opoka is AI-native
when:

1. **Text at the boundary, structure inside.** Models read and write OP-Text;
   tools use OP-Tree, OP-Bin and OP-JSON. All are lossless projections of one
   semantic model.
2. **One canonical form.** Every program has exactly one canonical text. Equal
   programs are equal strings and diffs are semantic.
3. **A small, regular, published grammar.** Context-free, simple lexer, ASCII
   tokens, introducer keywords, machine-readable for constrained decoding.
4. **Prefix-checkable bodies.** Given the signatures in scope, every prefix of
   a body can be type-checked.
5. **Locality.** Any function can be checked from its own text plus the
   signatures it uses. Nothing acts at a distance: no global inference, hidden
   context, implicit conversions, overloading, glob imports or token macros.
6. **Explicit contracts at boundaries.** Types, parameter modes, error
   channels, effects and (optionally) pre- and postconditions are all in
   signatures.
7. **Holes are first-class.** Incomplete programs can be checked, queried and
   partially run.
8. **Stable addressing.** Declarations have paths, nodes have stable paths, and
   edits target them.
9. **Repairable diagnostics.** Every diagnostic has a stable code and carries
   its fix as an edit.
10. **Familiar where the meaning is equal, distinct where it is not.**
11. **Measured, not asserted.** Each property above is tracked against
    first-attempt validity, repair-loop length and token cost, across several
    model families.

---

## 6. Experiment E1: token cost of candidate notations

Full method, data and caveats are in
[`research/experiments/e1-notation-tokens/`](research/experiments/e1-notation-tokens/README.md).
One 40-line program was written in 14 notations. The Rust, C23 and Zig
versions compile and pass the same behaviour tests (Rust 1.97, Clang 18,
Zig 0.17.1). Tokens were counted with four tokenizers from three vendors. On
ASCII code, Llama 3 matches `cl100k_base` exactly because it extends that
vocabulary.

| Notation | o200k tokens | Mean ratio vs Rust (4 tokenizers) | Longest `)))` run |
|---|---:|---:|---:|
| Rust | 251 | 1.00 | 2 |
| C23 | 353 | 1.43 | 3 |
| Zig | 266 | 1.06 | 1 |
| AX keyword + braces | 247 | 0.99 | 2 |
| AX keyword + braces + effect clauses | 255 | 1.02 | 2 |
| AX indentation | 227 | 0.90 | 2 |
| AX Lisp-style | 246 | 0.97 | 5 |
| AX terse ASCII sigils | 173 | 0.71 | 3 |
| AX Unicode symbolic | 277 | 1.03 | 2 |
| Explicit AST, S-expression | 513 | 1.99 | 8 |
| Explicit AST, JSON arrays (minified) | 672 | 2.52 | 8 |
| Explicit AST, JSON objects (minified) | 1,233 | 4.61 | 16 |
| Explicit AST, JSON objects (pretty) | 2,805 | 10.89 | 1 (16 counting whitespace) |

Across 17 constructs, Unicode spellings were never cheaper than ASCII ones.
Totals rose from 51 to 57–66 tokens depending on the tokenizer, and mathematical
angle brackets cost up to 8 tokens against 3 for `<T>`. NFKC normalization
rewrites `ℤ64` as `Z64`, so a symbol-based type name may not even survive a
text pipeline [M].

**What E1 settles:** symbolic compression and AST-as-JSON authoring are
rejected on cost alone. A keyword-and-brace notation costs the same as Rust.
Effect clauses cost about 3%. **What E1 cannot settle:** whether any notation is
*generated more reliably*. That needs E2.

---

## 7. Consolidated verdicts

| Source | Adopt | Adapt | Reject |
|---|---|---|---|
| C | C ABI for FFI; freestanding model; fixed-width integers; checked arithmetic | — | Preprocessor; headers; implicit conversions; UB in safe code |
| C++ | RAII; compile-time evaluation; contracts; portable SIMD types; static reflection (typed) | Concepts → definition-checked traits | Instantiation-time checking; exceptions; type-based overloading |
| Rust | Ownership and moves; Send/Sync-style properties; ADTs; exhaustive match; coherent traits; error values; core/alloc/std; `unsafe`; MIR; Miri-style interpreter; JSON diagnostics; strict provenance | Borrowing → value semantics + place-named views; inference → local and forward-only | Token macros; Deref coercions; free lifetime variables |
| Zig | Explicit allocator/I/O capabilities; comptime; error-return traces; `defer`/`errdefer`; bit-exact layouts; cross-compilation; own debug backend (later); C-only bootstrap (later) | — | Lazy analysis; duck-typed generics; mode-dependent UB |
| Odin | Distinct types; SoA layout (later) | Context → visible effects/capabilities | Hidden dynamic context |
| Ada/SPARK | Refinement subtypes; SMT contracts; absence of run-time errors; representation clauses; restricted concurrency profiles | — | — |
| Swift | Value semantics; call-site `try`; non-escapable views with declared dependence; sendability; typed errors | Argument labels (test in E7) | ARC by default; overload-driven inference |
| Carbon | Introducer keywords; partial-order precedence; checked generics | — | — |
| Jai | Compile speed as a metric; compiler as an API | — | Unrestricted compile-time I/O |
| Nim | Effect tracking precedent | C backend (deferred) | Style-insensitive names; untyped macros |
| Chapel | `forall` with defined semantics; structured tasks | Locality (post-1.0) | Mandatory runtime |
| Haskell | Traits from type classes; purity via effects; property-based testing | — | Laziness; global inference; GC |
| OCaml/OxCaml | Modes as qualifiers; explicit module interfaces | — | Untyped effects; GC |
| Assembly | Typed intrinsics; structured inline asm; naked functions; calling conventions; volatile/MMIO; fences | — | — |
| LLVM IR | Backend for optimised builds; textual IR tests | — | As Opoka's own IR; `undef`/`poison` model |
| MLIR | Ops with regions; dialect layering; per-op verifiers; progressive lowering | — | Dependency on MLIR (for now) |
| WebAssembly | Validation-first IR; machine-readable spec; later a target | — | — |
| Hylo | Value semantics; parameter conventions; exclusivity | — | — |
| Austral | Opt-in linear types; small checker | — | Strict linearity everywhere |
| Unison | Per-declaration content hashes for caching | — | Hash as identity |
| Koka | Effect polymorphism | Handlers (deferred) | — |
| Vale | — | Generational handles as an opt-in library | As the default |

---

## 8. Hypotheses and planned experiments

| ID | Hypothesis | Experiment | Phase |
|---|---|---|---|
| H1 | Prefix-checkable typing plus grammar-constrained decoding halves first-attempt compile errors on Opoka tasks, as in the TypeScript study. | **E2**: Opoka generation benchmark. Tasks with tests; first-attempt compile rate, repair iterations, total tokens and test pass rate; at least three model families from at least two providers; constrained vs unconstrained decoding. | 3 |
| H2 | With a compact in-context specification and structured diagnostics, Opoka's repair-loop token cost stays within 1.5× of Rust's for frontier models. | E2, plus **E3**: diagnostic-format A/B test (repair success per diagnostic style). | 3 |
| H3 | Value semantics plus declared-dependence views express at least 95% of the borrowing patterns in a systems-code corpus without `unsafe`. | **E4**: port representative `no_std` Rust modules (parsers, collections, drivers, allocators) and classify every borrow pattern. Run on 2026-12-22 on signatures: 92.0% before `in *p` was added, 99.2% with it (TD-053). [e4-ownership](research/experiments/e4-ownership/README.md) | 3 |
| H4 | Explicit effect clauses cost under 5% in tokens and catch allocation in interrupt context and blocking under a spinlock. | **E5**: extend E1 to a corpus; seeded-bug study. E1 measured about 3% on one program. | 2–3 |
| H5 | Labelled closers on declarations reduce nesting errors in long generated functions. | **E6**: A/B test inside E2. | 3 |
| H6 | Required argument labels reduce argument-swap errors without hurting other metrics. | **E7**: A/B test inside E2. | 3 |
| H7 | Checking one changed declaration takes under 50 ms at the median, enough for sub-second repair loops in million-line projects. | **E8**: compiler benchmark suite. | 4+ |
| H8 | Trapping on integer overflow by default costs under 3% run time after check elimination by range analysis. | **E9**: runtime benchmarks against wrapping and unchecked builds. | 6, 12 |
| H9 | One canonical form lowers the variance of generated code and the rate of formatting-only diffs. | Part of E2. | 3 |

**Open questions for Phase 2.** The concrete syntax (validated by E2). The form
of effect polymorphism. How allocator capabilities reach ordinary code:
explicit parameters, or capabilities resolved lexically and visible in
signatures. Whether module import cycles are allowed. The design of async and
the executor interface. The ABI stability policy. When, if ever, to build an
own native backend. Which tool to use for mechanising the core semantics.

---

## 9. References

**Languages and projects.** All accessed December 2026.
- Carbon roadmap: https://docs.carbon-lang.dev/docs/project/roadmap.html
- C++26: https://herbsutter.com/tag/reflection/ ; https://www.infoq.com/news/2025/06/cpp-26-feature-complete ; https://theregister.com/2026/03/31/cplusplus26_approved/
- Rust: https://blog.rust-lang.org/2025/03/26/adopting-the-fls/ ; https://blog.rust-lang.org/2026/08/04/enabling-polonius-alpha-on-nightly ; https://goals.rust-lang.org/2026/roadmap-borrow-checker-within.html ; https://blog.rust-lang.org/2025/01/09/Rust-1.84.0/ ; https://goals.rust-lang.org/2026/improve-cg_clif-performance.html
- Tree Borrows (PLDI 2025): https://pldi25.sigplan.org/details/pldi-2025-papers/42/Tree-Borrows
- Linux kernel Rust: https://lwn.net/Articles/1050308/ ; https://lwn.net/Articles/1050174/
- Android memory safety: https://blog.google/security/rust-in-android-move-fast-fix-things/
- Zig: https://ziglang.org/download/0.15.1/release-notes.html ; https://ziglang.org/download/0.16.0/release-notes.html ; https://andrewkelley.me/post/zig-new-async-io-text-version.html ; https://lwn.net/Articles/1046084/ ; https://ziglang.org/news/goodbye-cpp/
- Swift: https://forums.swift.org/t/experimental-support-for-lifetime-dependencies-in-swift-6-2-and-beyond/78638 ; https://forums.swift.org/t/pitch-3-compile-time-lifetime-dependency-annotations/84968
- SPARK and NVIDIA: https://www.adacore.com/uploads/techPapers/222559-adacore-nvidia-case-study-v5.pdf ; https://www.adacore.com/blog/proving-safety-at-scale-spark-risc-v-and-nvidias-security-strategy
- Jai: https://en.wikipedia.org/wiki/Jai_(programming_language)
- OxCaml: https://popl25.sigplan.org/details/POPL-2025-popl-research-papers/23/Data-Race-Freedom-la-Mode ; https://blog.janestreet.com/oxidizing-ocaml-parallelism/
- Hylo: https://github.com/hylo-lang/hylo-lang.github.io/blob/main/index.md
- Vale: https://vale.dev/blog/zero-cost-borrowing-regions-overview
- Austral: https://borretti.me/article/how-australs-linear-type-checker-works
- Unison: https://unison-lang.org/docs/language-reference/hashes
- Mojo: https://modular.com/blog/mojo-open-source
- WebAssembly 3.0: https://webassembly.org/news/2025-09-17-wasm-3.0/

**Compiler infrastructure.**
- V8, leaving Sea of Nodes: https://v8.dev/blog/leaving-the-sea-of-nodes
- Cranelift acyclic e-graphs: https://www.cfallin.org/blog/2026/04/09/aegraph
- JIT backend comparison (CGO 2024): https://home.cit.tum.de/~engelke/pubs/2403-cgo.pdf
- Cranelift maintainers on code quality: https://bytecodealliance.github.io/zulip-archive/stream/217117-cranelift/topic/Does.20cranelift.20aim.20to.20be.20optimizing.20compiler.20backend.3F.html
- MLGO: https://arxiv.org/abs/2101.04808v1 ; https://www.research.google/blog/mlgo-a-machine-learning-framework-for-compiler-optimization/

**AI and programming languages.**
- MultiPL-T (OOPSLA 2024): https://arxiv.org/html/2308.09895v6
- EsoLang-Bench (ICLR 2026): https://www.iclr.cc/virtual/2026/10014655
- In-context learning for esoteric languages (NeurIPS 2025): https://neurips.cc/virtual/2025/122346
- CangjieBench: https://arxiv.org/html/2603.14501v1
- Tokenmaxxing (2026): https://arxiv.org/pdf/2607.22807
- SimPy (ISSTA 2024): https://arxiv.org/abs/2404.16333v2
- Token Sugar: https://www.arxiv.org/pdf/2512.08266
- Aider, code in JSON: https://aider.chat/2024/08/14/code-in-json.html ; unified diffs: https://aider.chat/docs/unified-diffs.html
- GPT-5 grammar-constrained custom tools: https://developers.openai.com/cookbook/examples/gpt-5/gpt-5_new_params_and_tools
- Type-constrained decoding (PLDI 2025): https://arxiv.org/pdf/2504.09246v2.pdf
- SynCode: https://par.nsf.gov/servlets/purl/10633733
- Typed holes for LLMs (OOPSLA 2024): https://arxiv.org/abs/2409.00921
- Programming language confusion: https://arxiv.org/abs/2503.13620v2
- RustAssistant (ICSE 2025): https://arxiv.org/abs/2308.05177v1
- Vericoding benchmark: https://arxiv.org/abs/2509.22908v1 ; AlgoVeri: https://arxiv.org/html/2602.09464v2
- Universalis: https://queue.acm.org/detail.cfm?id=3746223

**Classic papers** (cited by title):
- Lattner and Adve, "LLVM: A Compilation Framework for Lifelong Program Analysis & Transformation", CGO 2004.
- Lattner et al., "MLIR: Scaling Compiler Infrastructure for Domain Specific Computation", CGO 2021.
- Haas et al., "Bringing the Web up to Speed with WebAssembly", PLDI 2017.
- Cytron et al., "Efficiently Computing Static Single Assignment Form and the Control Dependence Graph", TOPLAS 1991.
- Braun et al., "Simple and Efficient Construction of Static Single Assignment Form", CC 2013.
- Click and Paleczny, "A Simple Graph-Based Intermediate Representation", IR '95.
- Willsey et al., "egg: Fast and Extensible Equality Saturation", POPL 2021.
- Jung et al., "RustBelt", POPL 2018.
- Jung et al., "Stacked Borrows", POPL 2020.
- Racordon et al., "Implementation Strategies for Mutable Value Semantics", JOT 2022.
- Reinking et al., "Perceus: Garbage Free Reference Counting with Reuse", PLDI 2021.
- Brady, "Idris 2: Quantitative Type Theory in Practice", ECOOP 2021.
- Grossman et al., "Region-Based Memory Management in Cyclone", PLDI 2002.
- Omar et al., "Hazelnut: A Bidirectionally Typed Structure Editor Calculus", POPL 2017.
- Boehm and Adve, "Foundations of the C++ Concurrency Memory Model", PLDI 2008.
- Lahav et al., "Repairing Sequential Consistency in C/C++11", PLDI 2017.
- Leroy, "Formal Verification of a Realistic Compiler", CACM 2009.
- Kumar et al., "CakeML: A Verified Implementation of ML", POPL 2014.
- Yang et al., "Finding and Understanding Bugs in C Compilers", PLDI 2011.
- Lopes et al., "Alive2: Bounded Translation Validation for LLVM", PLDI 2021.
- VanHattum et al., "Lightweight, Modular Verification for WebAssembly-to-Native Instruction Selection", ASPLOS 2024.
- Wheeler, "Fully Countering Trusting Trust through Diverse Double-Compiling", 2009.
- N. J. Smith, "Notes on structured concurrency, or: Go statement considered harmful", 2018.
- Nystrom, "What Color is Your Function?", 2015.
