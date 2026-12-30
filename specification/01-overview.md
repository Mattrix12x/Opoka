# 01. Overview

*Draft 0.1. Informative, except §5 (Conformance), which is normative.*

## 1. What Opoka is

Opoka is a compiled systems programming language for programs that are mostly written by AI
models and checked by a compiler. It aims at the performance class of C, C++, Rust and Zig,
with memory safety and freedom from data races by default, and without a garbage collector.

Three properties shape every chapter:

- **Checkability before readability.** Every rule can be checked mechanically, and as early as
  possible. Most rules are checked on a prefix of the program, as it is being written (P5).
  Every rule a compiler checks has an identifier that its diagnostics cite (P12).
- **One meaning per spelling.** A program has one canonical text form (P2). Nothing that looks
  like another language means something different in Opoka (P11). Where C and Rust disagree,
  Opoka requires the parentheses, or the explicit form, that makes both readings agree.
- **Explicit at boundaries.** A function's signature states its effects, its failure type and,
  for returned borrows, what they depend on (P4, P8). Inside a body, types are inferred locally
  and forwards only.

## 2. Scope of version 0.1

Version 0.1 defines the language: lexical structure, syntax, types and traits, ownership and
borrowing, effects, error handling, concurrency and the memory model, modules and packages,
compile-time evaluation, attributes, unsafe code, foreign functions, hardware access, contracts
and holes. Chapters 04 to 12 name library items such as `Vec`, `Span` and `Atomic` where the
language depends on them. The full library is specified in later phases.

Opoka will not have:

- a garbage collector, exceptions or unwinding;
- implicit numeric conversions or `as` casts;
- macros or textual preprocessing;
- class inheritance;
- null pointers in safe code;
- undefined behaviour outside `unsafe` code.

Version 0.1 also defers the following, which later versions may add:

- closures whose results borrow from their captures (MEM-25);
- user-defined arithmetic operators (TYP-38);
- raw and multi-line string literals;
- type invariants.

The project does not include an operating system, kernel, bootloader or drivers. Opoka only
has to be able to express them.

## 3. The shape of a program

A **package** is a unit of distribution and compilation. It contains **modules**, one per source
file (chapter 09), and each module is a sequence of **items**: functions, types, traits,
implementations, constants, statics, `use` declarations and `extern` blocks (chapter 03). There
are no statements at the top level and no items inside function bodies.

An executable package has a root module with a `main` function. A freestanding program instead
names its entry point and its trap handler (chapter 11).

The [examples](examples/) show the language as it is meant to be written. Each covers one area:

| Example | Shows |
|---|---|
| [geometry.op](examples/geometry.op) | Structs, enums, `match`, a failure channel, generics |
| [errors.op](examples/errors.op) | `fails`, `try`, `catch`, `orelse`, `Result` as a value |
| [ownership.op](examples/ownership.op) | Moves, borrows, `in` dependence clauses, ref structs, linear types, allocators |
| [effects.op](examples/effects.op) | Effect clauses, effect-generic functions, interrupt handlers |
| [concurrency.op](examples/concurrency.op) | Scoped threads, mutexes, atomics with orderings, channels |
| [traits.op](examples/traits.op) | Traits, associated types, `dyn`, const generics, `@derive` |
| [hardware.op](examples/hardware.op) | Layout control, MMIO, unsafe with justifications, FFI, inline assembly |
| [contracts.op](examples/contracts.op) | `requires`, `ensures`, `old`, `result`, holes |
| [strings.op](examples/strings.op) | `str`, `String`, characters, byte strings, f-strings |

## 4. Representations

The program is one semantic model with several lossless projections (P1). This specification
defines **OP-Text**, the textual form stored in `.op` files, and its canonical layout (chapter
03 §9). The tree form (OP-Tree), its binary encoding (OP-Bin) and its JSON encoding (OP-JSON) are
specified with the compiler (docs/ARCHITECTURE.md §3). Each of them must round-trip through
OP-Text without loss.

## 5. Conformance

These rules apply to implementations, not to programs.

1. A conforming implementation accepts every program that satisfies every rule of this
   specification. It rejects every program that breaks a rule, and its diagnostic names the
   identifier of the first rule broken at each reported location.
2. Its diagnostics and outputs are deterministic. The same inputs, options and implementation
   version produce byte-identical results (P14).
3. A program that is accepted and contains no `unsafe` code has defined behaviour. Running it
   either produces the behaviour this specification gives it or stops with a trap
   (chapter 07). Undefined behaviour is possible only when `unsafe` code breaks an obligation
   that it declared (chapter 11).
4. Where this specification says a property is **implementation-defined**, the
   implementation documents its choice for each target. Examples are pointer width, maximum
   alignment and the default thread stack size.
5. An implementation may accept extensions only behind an explicit option. Programs that use an
   extension are not conforming Opoka programs.

## 6. Terms

- **Item**: a named top-level declaration. Its **DeclPath** is the module path followed by its
  name, as in `std.sync.Mutex`.
- **Place**: an expression that denotes storage: a variable, a field of a place, an element of
  a place, or the referent of a borrow (`*r`).
- **Move**, **copy**: a use of a place's value that ends the place's ownership of it (move), or
  leaves it intact because its type is `Copy` (copy).
- **Borrow**: a second-class reference to a place, either shared (`&T`) or exclusive
  (`&mut T`). Borrows cannot be stored in ordinary structs or returned without an `in` clause
  (chapter 05).
- **View**: a borrow of a sequence: `Span[T]`, `SpanMut[T]` and `str`.
- **Dependence**: the relation, written `in x`, between a returned borrow or view and the
  parameters it may borrow from.
- **Effect**: an observable capability a function may use. The v0.1 effects are `alloc`,
  `trap`, `block`, `suspend` and `io` (chapter 06).
- **Failure**: a typed error value returned through a function's `fails` channel. A failure is
  ordinary control flow and must be handled by the caller (chapter 07).
- **Trap**: an unrecoverable stop. In a hosted program it ends the process, and in a freestanding
  program it calls the trap handler. Overflow, out-of-bounds indexing and failed run-time
  checks trap.
- **Hole**: a typed placeholder `todo("note")` that lets an unfinished program be checked
  (chapter 12).
- **Canonical form**: the unique OP-Text layout of a program (chapter 03 §9).
