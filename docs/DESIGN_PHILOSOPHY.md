# Opoka design philosophy

**Status:** Phase 1 deliverable. **Date:** 2026-12-19.
**Evidence:** [RESEARCH.md](RESEARCH.md). **Decisions:** [TECHNICAL_DECISIONS.md](TECHNICAL_DECISIONS.md).

## 1. What Opoka is

Opoka is a statically typed, memory-safe systems programming language whose
primary author is an AI. It is meant for compilers, runtimes and, eventually,
operating systems. It has no garbage collector and needs no runtime. It gives
precise control over memory layout, hardware access and concurrency. Its
programs exist as a semantic model with a single canonical textual form, and
its compiler acts as a precise, fast and fully deterministic reviewer of
everything an AI writes.

Opoka is not a variant of Rust, C or Zig. It borrows from them only where the
research found a measurable advantage, and it departs from them where their
designs work against an AI author.

## 2. The central thesis

> **Human readability is not a goal. Checkability is.**

An AI writes code quickly, at scale and in parallel. It is also confidently
wrong in ways no human would be. It invents names, misremembers semantics,
imports idioms from a similar-looking language, and loses track of structure
over long outputs. The bottleneck of AI-authored software is therefore not
writing code but *knowing whether the code is right*. Opoka is designed so that
every mistake an AI author can make is detected:
- **as early as possible**: while generating, through constrained decoding and
  prefix checking, not after a full build;
- **as locally as possible**: in the declaration where it was made, not three
  modules away;
- **as precisely as possible**: with a stable error code, the exact node, what
  was expected and a repair the author can apply.

Then, with correctness established at compile time, the generated code must run
as fast as the best C, C++, Rust or Zig. Safety in Opoka is mostly free at run
time because it is mostly decided at compile time.

### 2.1 Unconventional semantics, conventional tokens

The directive permits a syntax that is "extremely unconventional, symbolic,
compressed". The research tested that freedom and found it is a trap (RESEARCH
§5.1–§5.3, §6):
- Models generate badly in languages they have not seen. Esoteric languages
  score 0–11% where mainstream languages score 85–95%.
- Unicode symbols save no tokens.
- AST-as-JSON costs 2–11× more tokens.
- The real cost of an unfamiliar language is failed attempts, not keystrokes.

Opoka is therefore unconventional where it pays: in its guarantees, its
explicitness, its single canonical form, its effect tracking and its compiler
protocol. Its *token shapes* are conventional enough for models to draw on what
they already know. Where a familiar spelling would carry a different meaning,
Opoka uses an unfamiliar one on purpose (P11).

## 3. Principles

Each principle says what it means, why it holds (with a pointer to the
evidence), and how it is enforced or measured. A principle without a check is a
wish. These are not wishes.

### P1. One semantic model, many lossless projections
A program *is* its semantic tree (OP-Tree). OP-Text (what models read and
write), OP-Bin (caches and packages), OP-JSON (tool interchange) and the human
diagnostic view are lossless projections of that one tree.
*Why:* models need text, and tools need structure (RESEARCH §5.2).
*Check:* property tests that round-trip every projection on generated programs.

### P2. One canonical form
Every program has exactly one canonical OP-Text. Formatting is not a degree of
freedom: the canonical printer is part of the language definition. The parser
accepts any layout, but tools emit only canonical text.
*Why:* equal programs become equal strings, diffs become semantic, content
hashes become stable, and models see one form in their context, which lowers
the variance of what they generate (hypothesis H9).
*Check:* `print(parse(t))` is idempotent; CI rejects non-canonical sources.

### P3. Right first time, then short repair loops, then fewer tokens
When notations or features compete, Opoka optimises in this order:
1. the probability that an AI's first attempt is valid;
2. the length of the repair loop when it is not;
3. token count.
*Why:* repair loops dominate agent cost; compression saves about 10–30% at
best, and only about a quarter of code tokens are syntax (RESEARCH §5.3).
*Check:* E2 measures (1) and (2) across several model families; E1-style
measurement covers (3).

### P4. Explicit at boundaries, inferred only locally and forwards
Function signatures state everything: parameter types and modes, return type,
error channel, effects and optional contracts. Inside a body, inference is
local and flows forwards only. A binding's type is fixed by the code before it.
*Why:* explicit boundaries make every function checkable on its own (P6);
forward-only inference makes prefixes checkable (P5).
*Check:* the type checker has no global inference engine and no backward
constraint propagation.

### P5. Prefix-checkability
Given the signatures in scope, every prefix of a function body can be
type-checked, and the checker can say whether a valid completion still exists.
The grammar is context-free with a lexer that needs no parser feedback, so a
model can be constrained to valid syntax while it generates.
*Why:* type-constrained decoding more than halved compile errors in published
work, and it needs exactly this property (RESEARCH §5.4).
*Check:* the grammar is machine-checked (LL(1) is the Phase 2 target);
prefix-checking is a tested API of the compiler.

### P6. Locality
Any declaration can be checked from its own text plus the *signatures* of what
it references. Nothing acts at a distance: no global inference, no implicit
conversions, no overloading by type, no glob imports, no token macros, no
hidden context.
*Why:* an AI edits one declaration at a time; a change must not silently alter
the meaning of distant code; exact dependencies enable incremental checking
(RESEARCH §5.7).
*Check:* the compiler computes each declaration's dependency set from its text
alone, and the test suite verifies there are no hidden dependencies.

### P7. No hidden behaviour
No hidden control flow (no exceptions), no hidden allocation, no implicit
copies of non-trivial values, no implicit conversions, no dynamic dispatch that
is not written as such, no destructor whose timing cannot be read from the
source.
*Why:* an AI must be able to predict cost and behaviour from the text it is
looking at (Zig's lesson, RESEARCH §2.4).
*Check:* each such operation has a visible spelling; there are lint and
compiler tests for each category.

### P8. Effects are part of the contract
A function's signature says whether it may allocate, trap, block, suspend or
perform I/O. Effects are checked, polymorphic where higher-order code needs it,
and erased before code generation.
*Why:* kernels need "never allocates", "never blocks" and "never traps" to be
provable. AI analysis needs to know what a call can do without reading its
body. E1 measured the cost at about 3% of tokens (RESEARCH §6).
*Check:* the effect checker; seeded-bug tests (E5).

### P9. Safe by default, unsafe by declaration
Safe Opoka has no undefined behaviour. Raw pointers, pointer arithmetic,
volatile and memory-mapped access, inline assembly and foreign calls are allowed
only inside `unsafe` regions. Each region carries a written justification, and
packages declare their use of `unsafe` in their manifest.
*Why:* memory safety by construction is now the measured norm for new systems
code (RESEARCH §3.8). Low-level control must still be complete (RESEARCH §2.14).
*Check:* a Miri-style interpreter detects undefined behaviour in unsafe code
under test; tooling reports a package's unsafe inventory.

### P10. Safety costs nothing at run time; performance is measured, not assumed
Ownership, effects and types are compile-time only. Run-time checks (bounds,
overflow) are on by default. They are removed by proof (range analysis,
contracts) or by an explicit, visible opt-out, never by switching build mode.
Opoka is never declared fast without reproducible benchmarks against C, C++,
Rust and Zig.
*Check:* the benchmark harness (TD-028); hypothesis H8 tracks the cost of
overflow checks.

### P11. No false friends
Reuse familiar spellings (`fn`, `struct`, `enum`, `match`, `let`, `if`, `for`,
`i32`) only where Opoka's meaning is the same. Where the meaning differs, use a
deliberately different spelling: parameter modes instead of `&`/`&mut`, the
error channel, effects, unsafe justifications.
*Why:* models confuse similar-looking languages and drift toward the one they
know best (RESEARCH §5.9).
*Check:* the Phase 2 syntax review keeps a table of every borrowed spelling and
the meaning it carries elsewhere; E2 tracks "foreign idiom" errors.

### P12. Every error is a repairable event
Every diagnostic has a stable code, the exact node, expected versus found, the
minimal context and, wherever one exists, a fix expressed as an edit, graded by
whether it is safe to apply automatically.
*Why:* compiler-guided repair is how AI authors converge, and diagnostics are
their user interface (RESEARCH §5.8).
*Check:* every diagnostic code has tests that trigger it, render it, and (where
a fix exists) apply the fix and re-check.

### P13. AI may choose; the compiler must prove
An AI, or any learned policy, may *choose* among transformations: what to
inline, how far to unroll, the order of passes. Every *transformation* is
either a rewrite rule proved correct once, or checked per instance. No AI
output is trusted as a transformation.
*Why:* this is the directive's requirement, and MLGO shows the pattern works in
production (RESEARCH §4.4).
*Check:* rewrite rules are admitted only with a passing proof; policy decisions
are logged and replayable.

### P14. Determinism everywhere
The same inputs give bit-identical outputs: binaries, diagnostics (content and
order), formatting, hashes and generated documentation. Parallelism must not
change results.
*Why:* reproducibility, cacheability, trust, and AI agents that need the same
answer to the same question.
*Check:* CI builds twice and compares; diagnostic order is tested.

### P15. Provider independence
Nothing in the language, compiler or protocol depends on a particular AI model,
vendor or service. The AI Interaction Protocol is plain JSON-RPC over standard
input and output. Grammar files use open formats. The compiler never calls the
network.
*Why:* the directive requires it, and Opoka must outlive any one model.
*Check:* the protocol has no vendor-specific fields; E2 runs at least three
model families from at least two providers.

### P16. Freestanding first
The core language and `core` library need no operating system, allocator or
runtime. Hosted services are a separate layer.
*Why:* Opoka's eventual purpose is operating-system work, and the language must
not require an existing OS at run time.
*Check:* the `core` test suite runs on a freestanding target.

### P17. Incomplete programs are first-class
Typed holes are part of the syntax. A program with holes can be checked,
queried ("what type fits here, and what is in scope?") and run up to the first
hole it reaches.
*Why:* models do better when told the expected type at the point they are
filling (RESEARCH §5.5); signatures-first, holes-later is a natural generation
order.
*Check:* the holes query API and its tests; release builds reject holes.

### P18. Measured simplicity
A feature enters Opoka only if it buys something measurable: safety, speed,
first-attempt validity, repair speed or expressive power that cannot be had
otherwise. Things that are merely nice are left out.
*Why:* the directive says so (execution rule 15), and every feature is another
thing a zero-training-data model must learn from the specification.
*Check:* the feature review checklist (§7) requires the measurement or the
argument.

## 4. Priorities and how conflicts are resolved

The directive ranks thirteen priorities, with AI-native generation and analysis
first, then performance, correctness and safety. In practice the top five are
not in tension most of the time, because Opoka makes safety a compile-time
property. Where they do conflict, these rules decide:

| Conflict | Rule |
|---|---|
| Safety vs performance | Safety by default through compile-time mechanisms. A necessary run-time check is removable by proof or by an explicit, local, visible opt-out, never by a global build mode. |
| Ease of generation vs explicitness | Explicitness wins at boundaries (signatures, effects, unsafe). Brevity is allowed inside bodies where it costs no checkability (local inference). |
| Token cost vs first-attempt validity | Validity wins (P3). |
| Expressiveness vs locality | Locality wins in safe code. The missing expressiveness lives in `unsafe` or in libraries built on it. |
| Familiarity vs semantic precision | Precision wins. Familiar spellings are used only where they do not mislead (P11). |
| Compile speed vs code quality | Both, through tiers: a fast debug path (interpreter, Cranelift) and an optimising release path (LLVM). |
| Determinism vs anything | Determinism wins. No feature may introduce non-reproducible builds. |
| Language power vs specification size | A smaller specification wins unless the feature passes P18. The whole core specification must fit in a model's context with room to work. |

## 5. Non-goals

- **Human readability as a design constraint.** Canonical OP-Text will be
  legible as a side effect of conventional tokens, but no decision is made for
  human taste.
- **Source compatibility with C, C++ or Rust.** Interoperation happens at the
  ABI level (C first).
- **A garbage collector or mandatory runtime.** Reference counting and
  generational handles may exist as libraries.
- **Operating-system development in this project.** Opoka must be *capable* of
  it. Building one is out of scope (directive, execution rules 11–12).
- **Coupling to any AI provider** (P15).
- **Novelty for its own sake.** Every unconventional choice must cite evidence.
- **Scripting or dynamic typing.**

## 6. Anti-patterns Opoka rejects

| Anti-pattern | Why it hurts an AI author | Seen in |
|---|---|---|
| Textual preprocessor and token macros | The program the compiler checks is not the program the model wrote or reads. Names appear from nowhere. | C, C++, Rust, Nim |
| Checking only on instantiation or reference | Errors surface late and far away; unreferenced code is never checked (observed in Zig 0.17.1) | C++ templates, Zig |
| Implicit conversions and integer promotions | Meaning depends on rules the model must recall perfectly | C, C++ |
| Overloading by type | Which function a call means depends on distant declarations | C++, Swift |
| Global or backward type inference | An early expression's type depends on later code; partial programs cannot be checked | Haskell, Rust (within bodies) |
| Significant whitespace | Layout errors become semantic errors; fragments cannot be moved without re-indenting; constrained decoding is harder | Python |
| Several equivalent syntaxes; style-insensitive names | No canonical form; more to learn; noisier diffs | C++, Nim |
| Glob imports | Names enter scope invisibly; dependencies are inexact | Rust, Java, Python |
| Exceptions as the default error mechanism | Invisible control flow; unwinding cost | C++, Java |
| Hidden dynamic context | State that no signature shows | Odin |
| Build-mode-dependent semantics | The same program behaves differently in debug and release | C, Zig, Rust (overflow) |
| Undefined behaviour in safe code | Miscompilation of plausible-looking code | C, C++ |
| Null by default | A whole class of errors that types could rule out | C, C++, Java |
| Unrestricted compile-time I/O | Non-reproducible builds; no sandbox | Jai |
| AI-friendliness claimed but not measured | Design by assertion | Several recent "AI-native" languages (RESEARCH §5.12) |

## 7. Feature review checklist

Every proposed feature must answer these questions in its specification entry
before it is accepted. The answers are kept with the specification.

1. **Canonical form.** Is there exactly one way to write it?
2. **Checkability.** Is it prefix-checkable and checkable locally (P5, P6)?
3. **Visibility.** Does it introduce hidden control flow, allocation,
   conversion, copying or dispatch (P7)?
4. **Effects and safety.** How does it interact with effects and with `unsafe`?
5. **Determinism.** Can it make builds non-reproducible?
6. **Diagnostics.** What can go wrong when it is used, and what are the codes
   and fixes?
7. **Cost.** What does it cost at run time, in compile time and in tokens?
   Where is that measured?
8. **AI evidence.** Is there evidence (or a planned E2 arm) that it helps or at
   least does not hurt first-attempt validity?
9. **Specification.** Is it in the machine-readable specification (grammar,
   typing rules, diagnostics)?
10. **Tests.** Positive, negative, round-trip and (where it affects code
    generation) differential tests.
11. **Provider independence.** Does it assume a particular model or vendor?
12. **Simplicity.** What would be lost without it (P18)?

Features move through four states: **proposed → specified → implemented →
verified**. Nothing is described as complete without the evidence for the last
state (directive, execution rule 4). Status is tracked in
`IMPLEMENTATION_STATUS.md` from Phase 2 onwards.

## 8. What success looks like

These are targets to be measured, not claims. Each names the experiment or
benchmark that will measure it.

| Target | Measure |
|---|---|
| First-attempt compile rate of frontier models on Opoka tasks no worse than on equivalent Rust tasks | E2 |
| Repair-loop token cost within 1.5× of Rust | E2, E3 (H2) |
| Zero undefined behaviour in safe Opoka; interpreter-clean test corpus for unsafe code | Conformance suite, interpreter |
| Optimised run-time performance within 5% of C and Rust (LLVM backend) on the benchmark suite | Phase 12 suite |
| Bit-identical builds across repeated runs on the same target | CI reproducibility job |
| Median re-check of one changed declaration under 50 ms | E8 (H7) |
| Core specification small enough to give a model in context with room to work | Specification size tracked per release |
