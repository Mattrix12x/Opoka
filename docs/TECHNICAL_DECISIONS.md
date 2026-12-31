# Opoka technical decisions

**Status:** a living log, begun in Phase 1 (2026-12-19) and updated in Phases 2 to 5 (2026-12-20 to 2026-12-23).
**Specification:** [../specification/](../specification/) (rule IDs such as SYN-9 point there).
**Evidence:** [RESEARCH.md](RESEARCH.md) (§ references below point there unless stated).
**Principles:** [DESIGN_PHILOSOPHY.md](DESIGN_PHILOSOPHY.md) (P1–P18).
**Structure:** [ARCHITECTURE.md](ARCHITECTURE.md).

Each record states its context, the options considered, the evidence, the
decision, its consequences, and what would make it worth revisiting. Records
are never deleted. A reversed decision is marked *Superseded by TD-nnn*.

**Status values**

| Status | Meaning |
|---|---|
| **Accepted** | Decided. Later phases build on it. |
| **Accepted, provisional** | The direction is decided; Phase 2 fixes the details and may adjust it, with evidence. |
| **Proposed** | Leading option; needs the named experiment or design work before acceptance. |
| **Deferred** | Deliberately postponed, with the trigger for reconsideration. |

## Index

| ID | Decision | Status |
|---|---|---|
| TD-001 | Rust for the reference compiler, under strict implementation rules | Accepted |
| TD-002 | Text at the model boundary, one semantic tree inside, lossless projections | Accepted |
| TD-003 | ASCII-only tokens; UTF-8 source; Unicode only in strings and comments | Accepted |
| TD-004 | Context-free, LL(1)-target grammar: introducer keywords, braces, explicit terminators | Accepted (Phase 2: 0 LL(1) conflicts; surface syntax in TD-040) |
| TD-005 | Canonical formatting is part of the language | Accepted |
| TD-006 | Path-based identity, BLAKE3 content hashes, declaration-addressed edits | Accepted |
| TD-007 | Type system core: nominal types, checked generics, no implicit conversions, local forward inference | Accepted (Phase 2: chapter 04) |
| TD-008 | Compile-time evaluation in a deterministic, sandboxed MIR interpreter | Accepted |
| TD-009 | No token macros; typed compile-time generation with inspectable output | Accepted, provisional; v0.1 scope narrowed by TD-043 |
| TD-010 | Memory model: value semantics, parameter modes, non-escapable views, opt-in linearity, unsafe pointers | Accepted, provisional; items 2 and 4 superseded by TD-035 |
| TD-011 | Effects in signatures; capabilities provided lexically and visibly | Effects refined by TD-036; capability passing superseded by TD-037 |
| TD-012 | Typed error channel, call-site markers, no unwinding, traps tracked as an effect | Accepted; refined by TD-038 and TD-042 |
| TD-013 | Data-race freedom by typing; structured concurrency; async as an effect; explicit orderings | Accepted, provisional (Phase 2: chapter 08) |
| TD-014 | Own multi-level IR (HIR/MIR/LIR), verified after every pass; MLIR-inspired, not MLIR | Accepted; carried out by TD-057, TD-058 and TD-070 |
| TD-015 | Backends: interpreter, then Cranelift, then LLVM via textual IR, then WebAssembly; own backend only on evidence | Accepted |
| TD-016 | Objects via the `object` crate; system linker or LLD; generated linker scripts | Accepted |
| TD-017 | C ABI explicit; native ABI unstable until maturity; explicit layout controls | Accepted, provisional (Phase 2: chapters 05 and 11) |
| TD-018 | Query-based incremental compilation from the start | Accepted; carried out by TD-065 |
| TD-019 | One structured diagnostic model with stable codes and edit-based fixes | Accepted |
| TD-020 | AI Interaction Protocol: JSON-RPC over stdio, plain-text edit envelopes, provider-neutral | Accepted |
| TD-021 | Determinism policy | Accepted |
| TD-022 | Numeric semantics: trap on overflow in every build; explicit wrapping and conversion | Accepted (Phase 2: chapter 04) |
| TD-023 | No undefined behaviour in safe code; documented, checkable preconditions for unsafe | Accepted |
| TD-024 | Library tiers `core` / `alloc` / `std` plus optional packages | Accepted |
| TD-025 | Bootstrap: permanent Rust root, gated self-hosting, fixpoint and diverse double-compiling | Accepted |
| TD-026 | Optimisation safety: AI may choose, the compiler must prove | Accepted |
| TD-027 | Testing policy | Accepted |
| TD-028 | Benchmarking policy | Accepted |
| TD-029 | Modules: explicit imports, no globs, acyclic packages | Accepted (Phase 2: chapter 09); cycles resolved by TD-041 |
| TD-030 | Contracts in the language; checked in every build unless proved; SMT tier later | Accepted, provisional; v0.1 scope in TD-045 |
| TD-031 | `unsafe` regions carry justifications; package-level unsafe inventory | Accepted (Phase 2: chapter 11, MOD-3) |
| TD-032 | Typed holes as syntax | Accepted, provisional; syntax in TD-044 |
| TD-033 | Machine-readable specification as the single source of truth | Accepted |
| TD-034 | File extension `.op`, compiler `opc` | Accepted |
| TD-035 | Second-class borrows `&`/`&mut` with dependence clauses; no lifetime parameters | Accepted, provisional |
| TD-036 | Default effect set `[trap]`; destructors have no effects; effect arguments inferred | Accepted, provisional |
| TD-037 | Allocators are type parameters with a `Global` default | Accepted, provisional |
| TD-038 | Failure channel: named escapable error types, `fails` before `->`, `try` never converts | Accepted, provisional |
| TD-039 | Operator precedence is a partial order | Accepted |
| TD-040 | Surface syntax: `[]` generics, `.` paths, call construction, statement blocks | Accepted, provisional |
| TD-041 | Module imports are acyclic within a package | Accepted, provisional |
| TD-042 | Traps end the process; no unwinding; no lock poisoning | Accepted |
| TD-043 | Closed attribute set; `@derive` is the only generated code in v0.1 | Accepted, provisional |
| TD-044 | Holes are `todo(..)` expressions of type `never` | Accepted, provisional |
| TD-045 | Contracts in v0.1: `requires`/`ensures`, no invariants yet | Accepted, provisional |
| TD-046 | The specification is executable | Accepted |
| TD-047 | Source text rejects hidden and bidirectional control characters | Accepted |
| TD-048 | The name is provisional; naming is isolated so a rename is mechanical | Accepted |
| TD-049 | The compiler's parser runs the generated LL(1) table, not hand-written descent | Accepted |
| TD-050 | Canonical printing: a flat layout engine and token-based comment rules | Accepted |
| TD-051 | Nesting limits of 256, and a 1 MB stack budget for every pass at the limit | Accepted |
| TD-052 | Fixes are tried before they are offered; only what can mean nothing else is `auto` | Accepted |
| TD-053 | `in *p`: a result may depend on what a borrow leads to, without the borrow | Accepted |
| TD-054 | Errors are recovered from in the innermost list, and diagnostic codes are rule IDs | Accepted |
| TD-055 | Edits address the module as it was before the batch, and only broken structure refuses them | Accepted |
| TD-056 | The protocol is JSON-RPC over lines, described by itself, with a conformance suite | Accepted |
| TD-057 | Typed programs are a tree of their own (HIR), beside the syntax tree | Accepted |
| TD-058 | Generic functions are checked once as they are written, and compiled once for each use | Accepted |
| TD-059 | `@derive` writes Opoka code, which is then checked like any other | Accepted |
| TD-060 | Ownership is a flow analysis; a dependence has one layer for each borrow behind it | Accepted, provisional |
| TD-061 | Effects are checked and then forgotten; any callable can stand behind `&fn(..)` | Accepted |
| TD-062 | The interpreter defines what programs mean, and calculates constants | Accepted |
| TD-063 | Cranelift compiles MIR directly until LIR exists | Superseded by TD-070 and TD-071 |
| TD-064 | The system's C compiler links | Accepted, provisional |
| TD-065 | What is kept between runs: modules found correct, and the code of functions | Accepted, provisional; carries out TD-018 |
| TD-066 | A type parameter always stands for a type with a known size | Accepted |
| TD-067 | Random programs are compared with Rust, for what is refused and for what they do | Accepted |
| TD-068 | An agent runs code in the interpreter, with limits and without access to anything | Accepted |
| TD-069 | Fixes that follow from types, `auto` only if nothing else could be meant | Accepted |
| TD-070 | Two representations of our own, MIR and LIR; LLVM IR only as a way to LLVM | Accepted; carries out TD-014 |
| TD-071 | Lowering puts every local in a slot; a pass makes values of what needs no memory | Accepted |
| TD-072 | Representations are verified in every build, and the verifiers are tested with damage | Accepted |
| TD-073 | What an optimiser may assume is tested while programs run | Accepted |
| TD-074 | Functions pass values of up to two scalars as scalars | Accepted, provisional |
| TD-075 | Inline assembly becomes functions that the system's assembler makes | Accepted |
| TD-076 | Orders of atomics are values; one that is not known is `seq_cst` | Accepted |
| TD-077 | One value, all data and an interpreted program's memory have at most 1 GiB each | Accepted |
| TD-078 | What a function may do is worked out from its code, not from its declaration | Accepted; refines TD-061 |
| TD-079 | Rewrite rules are data, and only a proof admits one | Accepted; carries out part of TD-026 |
| TD-080 | One walk with rules and a table of what is known, instead of an e-graph | Accepted; changes ARCHITECTURE §5 |
| TD-081 | Blocks are copied by way of slots | Accepted |
| TD-082 | Checks are removed by proof: bounds, and induction over loops | Accepted |
| TD-083 | Memory is divided into objects, and functions have summaries | Accepted |
| TD-084 | Policies choose between right answers, and a log is a policy | Accepted; carries out TD-026 |
| TD-085 | LLVM through its text form makes release builds, and Cranelift everything else | Accepted; carries out TD-015 |
| TD-086 | An allocation that nothing uses may be left out | Accepted, provisional |
| TD-087 | A profile counts blocks and gives hints | Accepted |
| TD-088 | A load says if it may read what nothing has written | Accepted; refines TD-070 |
| TD-089 | A guide of a few pages is part of the compiler | Accepted |
| TD-090 | A type parameter for a callable takes borrows by itself; `static F` keeps one | Accepted; changes TD-035 |
| TD-091 | A closure borrows what a captured borrow leads to | Accepted; refines TD-035 |
| TD-092 | `Box`, `String` and `Vec` are in the prelude, and a handler without a value may end | Accepted |
| TD-093 | A byte literal is an integer literal of type `u8` | Accepted |
| TD-094 | In a pattern, a name in upper case is a constant | Accepted; refines TD-040 |
| TD-095 | A target is one row in a table, and the other crates ask it | Accepted |
| TD-096 | Without a system, `opc` adds a start and a linker script, and a program can bring its own | Accepted |
| TD-097 | What a C compiler's library does is written in Opoka and linked as weak symbols | Accepted |
| TD-098 | Assembly names functions and statics with `in(sym)`, and `@naked` functions are assembly alone | Accepted; refines TD-028 |
| TD-099 | One text of `asm` for each line | Accepted; changes SYN-25 |
| TD-100 | Only the processor calls a handler of interrupts | Accepted |
| TD-101 | On ARM without a system, every access is aligned | Accepted |
| TD-102 | Kernels are targets of their own | Accepted |
| TD-103 | Operations on literals are calculated at once and have no effects | Accepted; changes TYP-6, EFF-5 |
| TD-104 | A function for some processors is unsafe to call elsewhere, and `has_feature` takes a literal | Accepted |
| TD-105 | `--cpu` asks Clang what a processor has | Accepted |
| TD-106 | RISC-V and WebAssembly are tried, and not added | Accepted; WebAssembly was added later (TD-192) |
| TD-107 | The compiler applies C's rules for values itself | Accepted; implements FFI-2 |
| TD-108 | A union can be `Copy` | Accepted; changes TYP-39 |
| TD-109 | Variadic functions can be called, and not defined | Accepted; implements FFI-7 |
| TD-110 | Strings for C have a literal and two types | Accepted; LEX-22, FFI-9 |
| TD-111 | Declarations come from headers, and Clang reads them | Accepted |
| TD-112 | Data for C can be part of the program | Accepted; changes CMP-6 |
| TD-113 | Functions at addresses are values of C function types | Accepted; FFI-10 |
| TD-114 | The command line names the libraries | Accepted; FFI-6 |
| TD-115 | Fields without an address are looked at as copies | Accepted; MEM-35, MEM-36 |
| TD-116 | Headers come from what is exported | Accepted |
| TD-117 | Literals are allowed in interpolations | Accepted; changes LEX-17 |
| TD-118 | Other languages meet Opoka at the C ABI | Accepted |
| TD-119 | Jumps as arms and prefix operators in interpolations are short forms | Accepted; changes SYN-19, SYN-38 |
| TD-120 | A box lends what it holds, and a `str` is an f-string | Accepted; changes TYP-3 |
| TD-121 | The library uses the names that agents know | Accepted |
| TD-122 | The library gives the same results on every machine | Accepted |
| TD-123 | `HashMap` keeps the order of insertion | Accepted |
| TD-124 | A dependence has a part for each place in a type where a borrow can be | Accepted; changes MEM-16 to MEM-24, TYP-30, TYP-41 |
| TD-125 | A scope of threads is a linear value | Accepted; changes CON-6, CON-7 |
| TD-126 | A function that can pause becomes a state machine in a frame of known size | Accepted; adds CON-25, changes CON-10 to CON-14, EFF-8 |
| TD-127 | The interpreter runs threads in many orders and finds races | Accepted; adds PRO-22 |
| TD-128 | No lock may be held where a task can pause | Accepted; adds CON-26, ATT-14 |
| TD-129 | A list and a text can do what a view of them can | Accepted; changes TYP-48, TYP-51 |
| TD-130 | Bounds for associated types stand in the parameter list | Accepted; adds TYP-53 |
| TD-131 | The name of a type in an effect list means what it does | Accepted; adds EFF-21, changes TYP-52 |
| TD-132 | Operators for generic numbers, and for nothing else | Accepted; adds TYP-54 |
| TD-133 | Bounds can tell two implementations apart | Accepted; changes TYP-35 |
| TD-134 | A map is asked with whatever stands for its key | Accepted |
| TD-135 | Some results may be ignored | Accepted; adds ATT-15, changes ERR-9 |
| TD-136 | Only the modules of the library that a program can reach are read | Accepted |
| TD-137 | Files close by themselves, and errors know the path | Accepted; changes EFF-12, EFF-15 |
| TD-138 | Ordered maps are B-trees, and their order may be another type | Accepted |
| TD-139 | A range can be of any type | Accepted; changes TYP-51 |
| TD-140 | Functions of mathematics are the library's own | Accepted |
| TD-141 | Methods of basic types can live outside of the prelude | Accepted; refines TD-136 |
| TD-142 | A type describes itself to a format, and attributes only change names | Accepted; adds ATT-16 |
| TD-143 | Closures can capture `self` | Accepted; changes SYN-37 |
| TD-144 | f-strings hold any expression without braces | Accepted; changes SYN-38 and LEX-17 |
| TD-145 | Small rules that the library ran into | Accepted; each stood in the way of code that is safe and that others would write too |
| TD-146 | Secrets decide neither branches nor addresses | Accepted |
| TD-147 | A failed `assert` shows what it compared, without anything from the program | Accepted; adds to ERR-12 |
| TD-148 | Random tests make inputs smaller through their choices | Accepted |
| TD-149 | The compiler shows what a module has | Accepted |
| TD-150 | Left out of the library | Accepted |
| TD-151 | `orelse` takes a block, as `catch` does | Accepted; changes SYN-32 and ERR-8 |
| TD-152 | Fewer reserved words | Accepted; changes LEX-8, LEX-9 and SYN-39 |
| TD-153 | More short forms with one canonical form | Accepted; extends TD-119, CAN-8, SYN-19, ERR-6 and SYN-26 |
| TD-154 | The count of a shift can be of any integer type | Accepted; changes TYP-6 |
| TD-155 | What can be formatted can stand where an f-string is expected | Accepted; extends rule 7 of TYP-3 |
| TD-156 | A closure may leave its dependence clause out | Accepted; changes MEM-20 and MEM-25 |
| TD-157 | Fixes that keep the meaning are certain | Accepted |
| TD-158 | Effects are still written, also on private functions | Accepted; looked at again after round 4 |
| TD-159 | The oldest version that is enough | Accepted |
| TD-160 | Packages are read, never run | Accepted |
| TD-161 | A package promises what it does | Accepted; extends TD-031 |
| TD-162 | Measurements are samples, and changes need two reasons | Accepted; carries out part of TD-028 |
| TD-163 | Lints are apart from rules, and speak only when they can show it | Accepted |
| TD-164 | Documentation is data first | Accepted |
| TD-165 | The language server is part of the compiler | Accepted |
| TD-166 | Variables in debuggers cost speed, so they are asked for | Accepted; extends TD-016 |
| TD-167 | The fuzzer changes trees, and an oracle asks for more than no crash | Accepted |
| TD-168 | Whole programs at random have a twin in Rust | Accepted; extends TD-067 |
| TD-169 | Tests say what they do not cover | Accepted |
| TD-170 | Proofs where a mistake would be silent | Accepted; extends TD-079 |
| TD-171 | Arguments of types and traits are held against their parameters where they are written | Accepted; changes TYP-34, TYP-36, TYP-47, EFF-8 |
| TD-172 | Comparisons say how they are made, and compare results before times | Accepted; carries out TD-028 |
| TD-173 | Large programs are built in parts, on all processors, and the result depends on neither | Accepted; extends TD-065 |
| TD-174 | The library does in large steps what can be done so | Accepted |
| TD-175 | A choice that our optimiser has made stays one | Accepted |
| TD-176 | Nothing short-lived is stored behind a `static` value | Accepted; changes MEM-24 |
| TD-177 | What the optimiser has made of a function is kept by all that it could see | Accepted; extends TD-065 and TD-173 |
| TD-178 | A choice is one value where text is written | Accepted; extends TD-120 and TD-155 |
| TD-179 | Exclusive borrows are lent wherever their type is written, and never from behind a shared one | Accepted; changes MEM-15, which said that only arguments and receivers lend |
| TD-180 | The compiler uses mimalloc on Unix, and a cheap hash inside | Accepted |
| TD-181 | What programs in the style of Rust need is repaired, and not only explained | Accepted; extends TD-157 |
| TD-182 | `x is pattern`, and a `match` as an arm of another one | Accepted; adds SYN-47 and changes SYN-19, SYN-20 and LEX-9 |
| TD-183 | The compiler in Opoka is translated from the one in Rust | Accepted; carries out TD-025 and ARCHITECTURE §12 |
| TD-184 | `static` goes inside, and nothing is stored where there is no room | Accepted; extends TD-178; changes TYP-29, SYN-37 and MEM-24 |
| TD-185 | Every rule has evidence, and the interpreter keeps its promise about unsafe code | Accepted; carries out TD-023 in part; changes UNS-10 |
| TD-186 | Advice must lead somewhere | Accepted; extends TD-052 and TD-069 |
| TD-187 | Vectors are a type of the library | Accepted; carries out TYP-25; ends the wait of ARCHITECTURE §8 for vectors |
| TD-188 | Loans say who may use memory | Accepted; carries out TD-023 for UNS-6 |
| TD-189 | Assembly that is not `pure` can say that it does no `io` | Accepted; extends HW-3 |
| TD-190 | Constants count as literals for effects | Accepted; extends EFF-5 |
| TD-191 | The language is called Opoka | Accepted; carries out TD-048 |
| TD-192 | WebAssembly with 64-bit addresses is a target | Accepted; changes TD-106 |
| TD-193 | Programs can check and run Opoka with the compiler in Opoka | Accepted |
| TD-194 | Programs for Windows need nothing but Windows | Accepted; changes TD-106 |

---

### TD-001: Rust for the reference compiler

**Status:** Accepted.
**Context.** The directive mandates Rust for the initial compiler and requires
it to be kept as a reference and recovery mechanism after self-hosting.
**Decision.**
- Stable Rust only. The minimum supported version is pinned with
  `rust-toolchain.toml` (initially 1.97, the installed toolchain).
- `#![forbid(unsafe_code)]` everywhere except crates that must emit or map
  executable code. Each exception is justified in that crate's README.
- Dependencies are few, permissively licensed and preferably pure Rust. Each
  one is recorded with its reason in `compiler/DEPENDENCIES.md`.
  Expected: `cranelift-*`, `object`, `gimli`, `blake3`, `indexmap`, and
  test-only crates such as `proptest`.
- *Update (2026-12-28):* `rust-version` in `Cargo.toml` says which Rust is needed at least. There is no `rust-toolchain.toml`,
  since later versions do as well, and nobody has to fetch another one.
- The implementation rules in ARCHITECTURE §3.1 are enforced by CI.

**Consequences.** + Memory-safe compiler, good tooling, Cranelift available
natively. − Rust compile times slow the compiler's own development, so crates
are kept small.
**Revisit if.** Never for the reference compiler. Self-hosting adds a second
implementation (TD-025); it does not replace this one.

### TD-002: Text at the model boundary, one semantic tree inside

**Status:** Accepted.
**Context.** The directive asks whether conventional source text is the best
representation for AI-generated programs, and proposes several
representations.
**Options.**
1. Structured only: models emit trees or graphs, for example JSON ASTs.
2. Projectional editing with no source text at all.
3. Text only, with the compiler building whatever it needs internally.
4. One semantic tree with lossless projections, where models use a canonical
   text.

**Evidence.**
- Models are text models, and code inside JSON is measurably worse (F4, §5.2).
- Explicit AST encodings cost 2× to 11× the tokens of a surface syntax and
  produce long runs of closing delimiters (E1, §6).
- Tools need stable structure for edits, caching and analysis (§5.6, §5.7).
- Projectional systems lose the Git and diff tooling every agent relies on.

**Decision.** Option 4. OP-Tree is the semantic model. OP-Text is its single
canonical text and the only form in which models read and write code. OP-Bin
and OP-JSON are lossless projections for caches and tools (ARCHITECTURE §2).
**Consequences.** + Keeps all text tooling working; puts the cost of structure
on the compiler, not the model. − The textual grammar must be designed with
more care, because it is load-bearing (TD-004).
**Revisit if.** E2 shows that models generating OP-Tree directly under schema
constraints beat OP-Text on first-attempt validity *and* total cost.

### TD-003: ASCII-only tokens

**Status:** Accepted.
**Evidence.**
- In E1, each of 17 constructs cost the same or more tokens with a Unicode
  spelling than with an ASCII one. Totals were 51 to 57–66 tokens depending on
  the tokenizer, with mathematical angle brackets up to 2.7× more expensive.
- The Unicode-symbolic program used 29% fewer characters than Rust but no
  fewer tokens.
- NFKC normalization rewrites `ℤ64` as `Z64`, so symbol-based names may not
  survive text pipelines (§6).

**Decision.**
- Source files are UTF-8, without a byte-order mark, with LF line endings.
- Keywords, operators, punctuation and identifiers are ASCII. Identifiers match
  `[A-Za-z_][A-Za-z0-9_]*`.
- Unicode is allowed only inside string and character literals and comments.
- No meaning ever depends on Unicode normalization.

**Consequences.** + Cheapest across all tokenizers tested; robust against
normalization; no confusable identifiers. − Mathematical notation is not
available as syntax. It can still appear in documentation and comments.
**Revisit if.** A future tokenizer family makes Unicode operators cheaper *and*
E2 shows a reliability benefit. Neither is expected.

### TD-004: Grammar class and shape

**Phase 2 update (2026-12-20).** The grammar is LL(1) with no conflicts, and Lark builds an LALR(1) parser from it without conflicts (SYN-1). The surface syntax is recorded in TD-040.

**Status:** Accepted, provisional. The concrete syntax is Phase 2 work,
validated by E2.
**Context.** The directive requires a syntax that is unambiguous, easy to
parse, efficient, consistent to generate, resistant to malformed programs and
suitable for very large projects.
**Options** (all measured in E1).
- Keyword-led with braces (0.99× Rust's tokens).
- Indentation-based (0.90×).
- Lisp-style S-expressions (0.97×, with closer runs of 5).
- Terse ASCII sigils (0.71×).
- Unicode-symbolic (1.03×).
- AST encodings (2–11×).

**Evidence.**
- Constrained decoding needs a context-free grammar with a simple lexer;
  type-constrained decoding needs prefix-checkable typing (F5, §5.4).
- Unfamiliar notation costs reliability far more than it saves in tokens
  (F1, F2).
- Similar-looking syntax with different meaning causes language confusion
  (F7).
- Models are reported to miscount long runs of closing parentheses in Lisp
  dialects [A] (§5.2), consistent with E1's closer-run measurement.
- Carbon's introducer keywords and partial-order precedence remove known
  parsing and reading ambiguities (§2.8).

**Decision.** OP-Text will be:
- context-free, with LL(1) as the target, checked mechanically in Phase 2;
- led by an introducer keyword for every declaration and statement;
- brace-delimited, with explicit statement terminators;
- whitespace-insignificant;
- built on a partial order of operator precedence, so mixing unrelated
  operators requires parentheses;
- written with `[ ]` for generic arguments, so `<` and `>` are only ever
  comparisons;
- parseable one declaration at a time.

Familiar spellings are reused only where the meaning matches (P11).

Rejected:
- **Indentation**: saves about 10% of tokens, but layout becomes semantic,
  constrained-decoding grammars need a stateful indentation lexer, and edited
  fragments must be re-indented.
- **S-expressions** as the surface syntax: no token saving, long closer runs,
  and little prior knowledge of systems code written that way. S-expressions
  remain available as a debugging dump of OP-Tree.
- **Sigils and Unicode symbols**: no meaning a model can draw on, or no saving
  at all.

**Consequences.** + Cost at parity with Rust (E1), compatible with grammar
constraints, robust to partial edits. − Not the most compact option. That is
accepted under P3.
**Revisit if.** E2 shows a different family has higher first-attempt validity.
Labelled closers on declarations (H5) and required argument labels (H6) are
tested as variants within this family.

### TD-005: Canonical formatting is part of the language

**Status:** Accepted.
**Decision.**
- The canonical printer defines the one canonical OP-Text of every tree (P2).
- The parser accepts any layout, but `opc fmt` emits canonical text, CI rejects
  non-canonical sources, and every tool that writes code writes canonical text.
- Content hashes are computed over OP-Bin, so layout never affects identity or
  caching.
- The printer's style (for example, four-space indentation and line width) is
  fixed in Phase 2 using E1-style token measurements.

**Consequences.** + Equal programs are equal strings; diffs are semantic;
models see one style. − The formatter's behaviour becomes part of the language
version and changes only with it.

### TD-006: Identity, hashing and edits

**Status:** Accepted.
**Options.** Hash as identity (Unison), line and column ranges (diff tools),
or path-based identity plus content hashes.
**Evidence.** Unison shows what exact content hashing buys, but making the hash
the identity takes code out of ordinary files and Git (§2.18). Simple,
text-like edit formats beat structured ones for models (§5.6).
**Decision.**
- Identity is `DeclPath` (`package::module::item`) for declarations and
  `NodePath` for nodes within a declaration (ARCHITECTURE §2.4).
- Each declaration has a BLAKE3-256 *interface hash* (its signature) and *body
  hash* (all of it), computed over canonical OP-Bin.
- Edits are `replace-decl`, `insert-decl`, `delete-decl`, `replace-node` and
  `fill-hole`. When a model writes them, they travel in a plain-text envelope
  (ARCHITECTURE §8.2).

**Consequences.** + Renaming a declaration changes its path, so it needs a
rename edit that updates references; the compiler provides one. Early cutoff
comes from interface hashes. − Two hashes per declaration to maintain.

### TD-007: Type system core

**Status:** Accepted, provisional.
**Evidence.**
- Definition-checked generics surface errors at the definition (Rust, Swift,
  Carbon). Instantiation-checked ones do not (C++, Zig) (§2.2, §2.4, §3.2).
- Prefix-checkable typing is what type-constrained decoding needs (§5.4).
- Full dependent types are out of proportion for systems needs (§3.2).

**Decision** (the direction; Phase 2 specifies):
- **Primitive types.** Fixed-width integers `i8`–`i128` and `u8`–`u128`;
  pointer-sized `isize` and `usize` (same meaning as in Rust, so same
  spelling); IEEE 754 `f32` and `f64` (`f16` and `f128` are candidates);
  `bool`; a Unicode scalar type.
- **Compound types.** Fixed arrays `[T; N]`, views over contiguous data,
  tuples, nominal structs and enums with payloads (tagged unions). Raw unions
  exist only in `unsafe` code. Portable SIMD vector types. Atomic types.
- **No null.** An optional type instead.
- **Functions.** Function types and closures. Closures capture by explicit
  mode.
- **Generics.** Traits checked at the definition, with coherence rules (Phase 2
  decides whether to use orphan rules or explicitly named instances).
  Monomorphisation by default; dynamic dispatch only when written.
- **Compile-time values** can be generic parameters, for array lengths, bit
  widths and layouts.
- **No implicit conversions. No overloading by type. No subtyping**, except
  where views of different provenance require it (Phase 2).
- **Inference** is bidirectional and local. A binding's type is determined by
  the code before it. Untyped integer literals take their type from context;
  where there is no context, the program is rejected with a fix.
- **No full dependent types** in v1. Refinement predicates live in contracts
  (TD-030).

**Consequences.** + Every function is checkable on its own, and prefix
checking is possible. − More annotations than Rust in some bodies, for example
an empty collection's element type must be stated.
**Revisit if.** E2 shows annotation burden is a leading cause of first-attempt
failure.

### TD-008: Compile-time evaluation

**Status:** Accepted.
**Evidence.** Zig and C++ show the value of compile-time evaluation in one
language. Jai shows the danger of letting it do I/O (§2.2, §2.4, §2.9).
**Decision.**
- Compile-time code runs in the MIR interpreter (ARCHITECTURE §4.6). The
  semantics are the same as at run time, up to target-dependent sizes, which
  are explicit.
- Evaluation is deterministic, with a fuel limit.
- There is no ambient I/O. The only readable inputs are declared,
  content-hashed build inputs.

**Consequences.** + Reproducible, cacheable, sandboxed. − Build-time code
generation that needs the network or the environment must be a separate,
declared build step.

### TD-009: Metaprogramming

**Phase 2 update (2026-12-20).** Version 0.1 has `@derive` as its only code generation (TD-043). Typed generators remain the plan.

**Status:** Accepted, provisional.
**Evidence.** Token-level macros hide code from tools and from models, and make
dependencies inexact (§2.3, §5.7). C++26 adopted static reflection because
typed metaprogramming is in demand (§2.2).
**Decision.**
- No token-level or textual macros.
- Metaprogramming is ordinary compile-time code. It inspects types through a
  typed reflection interface and produces OP-Tree fragments, which are
  type-checked like any other code.
- Generated declarations are materialised. `opc expand` shows them as canonical
  OP-Text, they have `DeclPath`s, and they are cached by hash.

**Consequences.** + Nothing is invisible to tools or models. − Less flexible
than procedural macros; domain-specific syntax extensions are not possible.
That is intended.

### TD-010: Memory model

**Phase 2 update (2026-12-20).** Items 2 (parameter modes) and 4 (how views name dependence) are superseded by TD-035. The other items stand and are specified in chapter 05.

**Status:** Accepted, provisional. Formal rules come in Phase 2, and the
coverage hypothesis H3 is tested by E4.
**Context.** The directive requires:
- no mandatory garbage collector;
- automatic memory safety, with ownership and lifetime analysis;
- allocation analysis at compile time;
- stack, heap and custom allocators;
- explicit layouts and atomics;
- pointer arithmetic where explicitly permitted;
- hardware-level access;
- ordinary programs that do not manage every allocation by hand.

**Options.** Tracing GC; reference counting; Rust-style borrows with lifetime
variables; mutable value semantics; value semantics plus non-escapable views;
strict linear types; generational references; modes (compared in §3.3).
**Evidence.**
- Rust needed eight years to move from NLL to Polonius alpha, and its own
  roadmap now targets place-based lifetimes (F12).
- Hylo shows most code needs no lifetime annotations under value semantics
  (F11).
- Swift added non-escapable `Span` views with declared lifetime dependence for
  performance-critical borrowing (F11).
- A strict linear checker can be about 600 lines (§2.18).
- Generational references cost 2–11% at run time (§2.18).

**Decision.**
1. **Values are independent.** Assignment and passing transfer or copy values,
   never alias them. Copying a value that is not trivially copyable is written
   explicitly.
2. **Parameter modes** replace references in signatures. Provisional names:
   `in` (shared read access), `inout` (exclusive mutable access), `sink`
   (ownership transfer) and `out` (initialisation). Modes that mutate or
   consume are also marked at the call site, so a function can be understood
   without opening its callees (P6).
3. **The law of exclusivity** is enforced statically on MIR: no overlapping
   accesses where one of them writes.
4. **Non-escapable views** (slices, iterators, parsers over borrowed input)
   declare which parameter or place they depend on. They may not outlive it or
   escape it. There are no free lifetime variables.
5. **Owned heap types** have deterministic destruction. Shared ownership exists
   only as explicit library types with reference counting.
6. **Affine by default** (values may be dropped implicitly). **Linear opt-in**
   for resources that must be consumed explicitly.
7. **Raw pointers** carry provenance and are usable only in `unsafe` code
   (TD-023, TD-031). Graph-shaped data uses indices or handles into arenas in
   safe code, or `unsafe` internally behind a safe interface.
8. **Allocation** requires the `alloc` effect and an allocator capability
   (TD-011). There is no hidden allocation (P7).

**Consequences.** + Ownership checking is local and has few annotations; fits
data-race freedom (TD-013); matches where Swift and Rust are heading. − Less
expressive than Rust for long-lived borrowed structures; some patterns need
arenas or `unsafe`.
**Revisit if.** E4 finds coverage of systems borrowing patterns below 95%
without `unsafe`. The fallback is to add place-named lifetime parameters on
types, in the style of Rust's roadmap.

### TD-011: Effects and capabilities

**Phase 2 update (2026-12-20).** The default effect set is `[trap]`, not empty (TD-036). Lexically provided capabilities are superseded by allocator type parameters (TD-037).

**Status:** Effects accepted, provisional. Capability passing proposed (Phase 2
with E5).
**Evidence.**
- Kernels need statically provable "does not allocate / block / trap" (§2.14,
  ARCHITECTURE §6.2).
- Effect systems are workable when they support polymorphism (Koka). They are
  unworkable without it (Java checked exceptions) (§3.2).
- Zig passes allocators and I/O as explicit values; Odin passes them in a
  hidden context (§2.4, §2.5).
- Explicit effect clauses cost about 3% of tokens in E1.

**Decision.**
- **Vocabulary for v1:** `alloc`, `trap`, `block`, `suspend` and `io`.
- A function with no effect clause has none of these effects. That is the
  canonical form for the empty set, and impure code must say so; a missing
  effect is an error that names the clause to add.
- Higher-order functions are generic over effects.
- Effects are erased before code generation. Foreign declarations must state
  their effects.

**Proposed: lexically provided capabilities.** The concrete allocator or I/O
implementation is supplied by an enclosing scope, along the lines of
`with alloc = arena { ... }`. Every function that declares the matching effect
receives it as a hidden argument, resolved at compile time. On hosted targets
the program root provides defaults. Freestanding code without a provider is a
compile error.

This keeps the information visible in signatures, unlike Odin's context. It
also spares ordinary code from threading parameters by hand, unlike Zig's.

The explicit-parameter alternative stays on the table until E5 compares the
two on token cost and first-attempt validity.

**Consequences.** + Allocation-free, non-blocking and trap-free code becomes
provable, and signatures say what calls can do. − An annotation burden on
impure code, measured at about 3%.

### TD-012: Error handling

**Phase 2 update (2026-12-20).** Details in TD-038 and TD-042, and in chapter 07.

**Status:** Accepted, provisional.
**Evidence.** Exceptions hide control flow; result values compose; Swift's
call-site `try` keeps failure points visible locally; Zig's error-return
traces are cheap and helpful (§3.7).
**Decision.**
- **Expected failures:** the signature declares a typed error channel
  (provisionally `-> T fails E`), where `E` is a closed enumeration. Every call
  that can fail carries a mandatory marker (provisionally `try`). Errors are
  ordinary values returned by the normal return path. There is no unwinding.
- **Debug builds** record error-return traces.
- **Programming errors**, such as a failed bounds or overflow check or an
  explicit `trap`, are not errors in this sense. They are the `trap` effect
  (TD-011). The default trap handler aborts. Kernels and bare-metal targets
  install their own. Unwinding may be added later as an opt-in for hosted
  targets, if a concrete need appears.

**Consequences.** + Every failure point is visible in the text; error paths
cost nothing beyond a branch. − More explicit plumbing than exceptions.

### TD-013: Concurrency

**Status:** Accepted, provisional.
**Evidence.** Data-race freedom by typing works in Rust, Swift 6, OxCaml and
Pony; structured concurrency prevents leaked tasks; colouring is the cost of
async (§3.6).
**Decision.**
- **No data races in safe code.** Values are independent (TD-010). Sharing
  needs types that declare synchronisation: atomics, locks, channels, immutable
  shared values. Whether a type can be sent to or shared with another thread is
  derived automatically and checked at thread and task boundaries.
- **Structured concurrency by default.** Tasks are scoped to a block. Detached
  tasks need an explicit, visible opt-in.
- **`suspend` is an effect.** Async functions compile to stackless state
  machines. There is no built-in runtime or executor; executors are libraries
  behind a standard interface.
- **Atomics** state their memory ordering at every operation (`relaxed`,
  `acquire`, `release`, `acq_rel`, `seq_cst`; no `consume`). The specification
  defines the memory model formally, based on RC11.
- **Kernel profiles** may restrict blocking and suspension, in the style of
  Ada's Ravenscar profile.

**Consequences.** + Concurrency mistakes are compile errors with precise
diagnostics. − Colouring exists, but it is visible and checkable as an effect.
**Revisit if.** E2 shows structured concurrency defaults block common systems
patterns.

### TD-014: Intermediate representations

**Status:** Accepted. Carried out by TD-057 (HIR), TD-058 (MIR) and TD-070 (LIR).
**Options.** LLVM IR as Opoka's only IR; MLIR with custom dialects; a custom
multi-level IR.
**Evidence.**
- LLVM IR cannot carry Opoka's ownership and effect facts naturally, and its
  `undef`/`poison` model is subtle (§2.15).
- MLIR would bring a large C++ dependency (§2.16).
- Block-argument SSA with per-pass verification is the modern consensus
  (§3.1).
- V8 left Sea of Nodes (§3.1).

**Decision.** HIR (the typed OP-Tree), MIR (a place-based control-flow graph,
where ownership, effects and contracts are checked) and LIR (SSA with block
arguments and machine types). Each has a verifier and a round-tripping textual
form (ARCHITECTURE §4). The design follows MLIR's ideas (operations, regions,
layered dialects) without depending on MLIR.
**Revisit if.** GPU or accelerator targets become a goal; then MLIR is
re-evaluated as a lowering target from LIR.

### TD-015: Backends

**Status:** Accepted.
**Evidence.**
- Cranelift is pure Rust and supports x86-64 and AArch64. Its compile-speed
  advantage is real but modest: 20–35% in a database JIT study, 5–12% for Rust
  incremental builds. Its code is comparable to unoptimised LLVM output (§4.1).
- Zig's own backend made debug builds 5× faster (§2.4).
- This machine has LLVM 18 tools but no headers, and Clang 18 compiles textual
  LLVM IR to objects [M] (ARCHITECTURE §15).

**Decision.**
1. The MIR interpreter is the reference semantics, from Phase 4.
2. Cranelift is the first native backend (x86-64, AArch64), from Phase 4.
3. LLVM, through textual IR compiled by a pinned Clang, serves optimised
   builds and fair performance comparisons, from Phase 6.
4. WebAssembly by direct emission, in Phase 7.
5. An own native backend only when measured compile-time or control needs
   justify it.
6. A C backend is deferred, as a portability and bootstrap option.

**Consequences.** + A working native compiler early, with no C++ dependency.
− Optimised performance waits for Phase 6, and the textual route ties Opoka to
LLVM's textual IR format, which is pinned per release.
**Revisit if.** Textual IR proves a bottleneck. The alternative is LLVM's C API,
which needs development headers.

### TD-016: Objects and linking

**Status:** Accepted.
**Decision.**
- Object files are written with the `object` crate (ELF, Mach-O, COFF) on the
  Cranelift path. On the LLVM path Clang writes them.
- Linking uses the system linker or LLD. Opoka generates linker scripts for
  freestanding and bare-metal images.
- DWARF is produced via `gimli` on the Cranelift path.
- An own linker is deferred. It is reconsidered only if link time or
  kernel-image needs demand it.

### TD-017: ABI, layout and FFI

**Status:** Accepted, provisional.
**Decision.**
- **Foreign interfaces.** The C ABI is the foreign-function baseline and is
  always explicit: `extern "c"` declarations and `layout(c)` types. Foreign
  declarations state their effects and safety preconditions.
- **Native ABI.** Opoka's own ABI and default layouts are unstable until the
  maturity review (Phase 14). Default layout is chosen by a deterministic,
  documented algorithm that may reorder fields to reduce padding.
- **Explicit layouts.** `layout(c)`, packed layout, integer-backed bit layouts
  for hardware registers (as in Zig's packed structs), explicit alignment and,
  in `unsafe` code, explicit field offsets.
- **C++.** Interoperation goes through C-compatible interfaces.
- **Rust.** Interoperation uses the C ABI, since Rust has no stable ABI.

### TD-018: Incremental compilation

**Status:** Accepted.
**Decision.** Compiler phases are pure, memoised queries at declaration
granularity, with early cutoff on interface hashes and deterministic parallel
execution (ARCHITECTURE §3.4). The first implementation is a small in-house
engine behind a trait. The `salsa` crate is evaluated in Phase 4 against
determinism, parallelism and persistence requirements.
**Consequences.** + Fast re-checks for repair loops (H7). − More structure
from the start than a batch compiler needs.

### TD-019: Diagnostics

**Status:** Accepted.
**Evidence.** Repair loops depend on diagnostics (F8); `rustc`'s structured
suggestions with applicability grades work well (§4.3).
**Decision.**
- One structured diagnostic object per problem (ARCHITECTURE §7).
- Stable codes from a versioned registry in `specification/`. Each code has
  triggering tests and an `opc explain` entry.
- Fixes are expressed as OP-Edits graded `auto`, `review` or `hint`.
- Renderers produce human text, JSON, SARIF, LSP and model-oriented text.
- Ordering is deterministic.

### TD-020: AI Interaction Protocol

**Status:** Accepted.
**Decision.**
- JSON-RPC 2.0 over standard input and output, with every method mirrored as
  an `opc` subcommand.
- Initial methods: `check`, `check_prefix`, `signature`, `type_at`, `holes`,
  `dependencies`, `dependents`, `grammar`, `spec`, `apply_edits`, `format`,
  `run`, `test` and `explain` (ARCHITECTURE §8).
- Model-written code travels in plain-text edit envelopes.
- No network access and no vendor-specific fields (P15).
- An LSP server reuses the same queries.

**Consequences.** + Any agent from any provider gets the same capabilities.
− A protocol to version and keep stable from Phase 3 onwards.

### TD-021: Determinism

**Status:** Accepted.
**Decision.** The rules in ARCHITECTURE §10:
- no randomly seeded iteration on output paths;
- stable merge order for parallel results;
- sorted diagnostics;
- no timestamps;
- remapped paths;
- pinned external tools recorded in a build manifest;
- a CI job that builds twice and compares.

Any feature that would break reproducibility is rejected (DESIGN_PHILOSOPHY
§4).

### TD-022: Numeric semantics

**Status:** Accepted, provisional. The cost is measured by E9.
**Evidence.** Rust traps on overflow in debug and wraps in release by default;
Zig's ReleaseFast makes overflow undefined; Swift traps always (§2.3, §2.4,
§2.7). Semantics that depend on the build mode are rejected (P10).
**Decision.**
- Integer overflow, division by zero and shifts by at least the bit width trap,
  in every build.
- Wrapping, saturating and checked operations are explicit, named operations.
  Unchecked operations exist only in `unsafe` code.
- There are no implicit conversions. Widening conversions are infallible named
  functions; narrowing conversions are fallible, or explicitly truncating.
- Floating point is IEEE 754 with no fast-math by default. Relaxed
  floating-point semantics is an explicit opt-in for a function or block.

**Consequences.** + The same behaviour in every build, and overflow bugs
become loud. − Some run-time cost before check elimination (hypothesis H8:
under 3% after elimination).
**Revisit if.** E9 shows a cost above 3% that check elimination cannot remove.

### TD-023: Undefined behaviour

**Status:** Accepted.
**Decision.**
- Safe Opoka has no undefined behaviour.
- Every unsafe operation lists its preconditions in the specification; breaking
  one is undefined behaviour.
- The aliasing model for unsafe code is specified formally. It is informed by
  Tree Borrows, and simpler, because safe Opoka has no first-class references.
- The MIR interpreter detects precondition violations during tests, as Miri
  does for Rust.

### TD-024: Library tiers

**Status:** Accepted.
**Decision.** `core` needs nothing; `alloc` needs an allocator capability;
`std` needs a hosted OS; optional packages declare what they need
(ARCHITECTURE §9). Freestanding programs use `core`, plus `alloc` if they
provide an allocator. OS-specific subsystems stay out of the standard library
(directive, Phase 9).

### TD-025: Bootstrap and self-hosting

**Status:** Accepted.
**Decision.**
- The Rust compiler is the permanent stage 0, reference oracle and recovery
  path.
- Self-hosting is a definite plan, but it starts only when all of these hold:
  1. the specification covers everything the compiler's own source uses;
  2. the reference compiler passes at least 95% of the conformance suite;
  3. backend differential fuzzing has run clean for an agreed number of hours;
  4. the parts of `core`, `alloc` and `std` that the compiler needs are
     implemented and tested;
  5. the TD-021 reproducibility job passes.
- Self-hosting counts as complete only when stage 2 and stage 3 are
  bit-identical, and a diverse double-compile against the Rust stage 0 agrees
  (ARCHITECTURE §12).

### TD-026: Optimisation safety

**Status:** Accepted. Carried out by TD-079 and TD-084.
**Decision.**
- AI or learned policies may choose; only proved transformations run
  (P13, ARCHITECTURE §5).
- Every rewrite rule needs an SMT proof before it is admitted (the tooling
  arrives in Phase 6; until then a reviewed core set with exhaustive
  small-width tests).
- Complex passes are checked by differential testing and, where feasible,
  per-instance translation validation.
- Policy decisions are logged and replayable.

### TD-027: Testing policy

**Status:** Accepted.
**Decision.**
- Tests are written alongside every feature and every bug fix, with the layers
  listed in ARCHITECTURE §11.
- A change that adds a feature without positive, negative and, where relevant,
  differential tests does not merge.
- Each diagnostic code has tests.
- Fuzzing runs continuously once the parser exists.

### TD-028: Benchmarking policy

**Status:** Accepted.
**Decision.**
- **Comparisons.** C and C++ with Clang and GCC at `-O2`/`-O3`; Rust at
  `opt-level=3`; Zig in ReleaseFast and ReleaseSafe. Compiler versions are
  pinned and recorded.
- **Suites.**
  - Algorithmic kernels: sorting, hashing, checksums, matrix multiplication,
    n-body, allocation-heavy trees.
  - Systems kernels: memory copy, ring buffers, allocators, schedulers,
    parsers.
  - Compile-time benchmarks: cold, incremental, and single-declaration
    re-check.
  - Binary size and start-up time.
- **Method.** Warm-up runs, many repetitions, medians with a dispersion
  measure, and a recorded environment (CPU, kernel, frequency governor). Raw
  data is committed. Regression detection runs in CI.
- **No performance claim without these data** (directive, Phase 12).

### TD-029: Modules and visibility

**Phase 2 update (2026-12-20).** Accepted. Intra-package cycles are forbidden (TD-041). The rules are in chapter 09.

**Status:** Proposed.
**Proposal.**
- Imports are explicit, with no glob imports.
- The prelude is minimal and fixed per language version.
- Visibility is private by default, with public and package-wide levels.
- The package dependency graph must be acyclic.
- Whether modules *within* a package may import each other cyclically is open.
  Forbidding cycles helps incremental compilation and analysis; allowing them
  helps mutually recursive types. Phase 2 decides, using E8 compile-time data.

### TD-030: Contracts and verification tiers

**Phase 2 update (2026-12-20).** Version 0.1 scope in TD-045. Invariants are deferred, which this record had asked for in Phase 2.

**Status:** Accepted, provisional.
**Evidence.** SMT-automated verification is the form models handle best: 82%
in Dafny against 27% in Lean (F9). SPARK makes "absence of run-time errors" a
practical target (§2.6).
**Decision.**
- Preconditions, postconditions and invariants are part of the syntax and the
  IR from Phase 2.
- **Contracts are checked at run time in every build** unless the verifier has
  proved them, or a specific check is suppressed inside an `unsafe` region. This
  avoids build-mode-dependent semantics (P10).
- The contract language is restricted to what SMT solvers decide well:
  side-effect-free expressions, bounded quantifiers, arithmetic, and
  comparisons over values and views.
- Static verification is introduced in tiers, as in RESEARCH §3.4. Absence of
  run-time errors comes first, after Phase 11.

### TD-031: The unsafe boundary

**Status:** Accepted, provisional.
**Decision.**
- `unsafe` regions carry a written justification, and `unsafe` functions
  declare their preconditions.
- Each package's manifest declares whether it uses `unsafe`. Tooling reports
  every unsafe region in a dependency tree.
- Safe wrappers around unsafe code are the expected structure, as in Rust's
  standard library and kernel bindings.

### TD-032: Typed holes

**Phase 2 update (2026-12-20).** Syntax decided in TD-044. Version 0.1 has expression holes only.

**Status:** Accepted, provisional. The syntax comes in Phase 2.
**Evidence.** Models do better when given the expected type and bindings at
the point being filled (F6, §5.5).
**Decision.**
- A hole (illustratively `?name`) may appear wherever an expression, type or
  block may appear.
- Programs with holes are checked, and the compiler reports each hole's
  expected type, allowed effects and in-scope names (ARCHITECTURE §8.1).
- The interpreter traps on reaching a hole. Release builds reject holes.

### TD-033: Machine-readable specification

**Status:** Accepted.
**Evidence.** WebAssembly 3.0's specification is generated from a single
machine-readable source (§2.17). A zero-training-data language must be
learnable from a compact specification (F1).
**Decision.**
- `specification/` holds the source of truth in machine-readable form: the
  grammar in a defined EBNF dialect, keyword and operator tables, node kinds,
  typing rules in a structured format chosen in Phase 2, and the diagnostic
  registry.
- From these the project generates parser tests, Lark and GBNF grammars,
  reference documentation, and a compact specification for models.
- Prose explains the rules but does not define them.
- The compact core specification is size-tracked. The provisional target is to
  stay under 30,000 o200k tokens, so it fits in a model's context with room to
  work.

### TD-034: Names

**Status:** Accepted.
**Decision.** Source files use the `.op` extension. The compiler executable is
`opc`. Further tool names are chosen in Phase 10.


### TD-035: Second-class borrows with dependence clauses

**Status:** Accepted, provisional. Supersedes TD-010 items 2 and 4.
**Context.** TD-010 proposed parameter modes (`in`, `inout`, `sink`, `out`) in place of
references, in the style of Hylo.
**Decision.** Borrows are the types `&T` and `&mut T`, and views are `Span[T]`, `SpanMut[T]` and
`str`. All of them are second-class ref types: they live in locals, parameters, ref structs and
results with a dependence clause, and nowhere else (TYP-28, MEM-22). A result that borrows names
the parameters it borrows from with `in` (SYN-11, MEM-17 to MEM-21). A `&mut` parameter may
declare what its referent may come to hold (MEM-24). Borrows of static data have the type
`static T` (TYP-29). Generic parameters admit ref and linear types only when declared `ref T` or
`linear T` (TYP-30). Call sites mark exclusive access with `&mut x`, as TD-010 required of
mutating modes. Moves are not marked, and the compiler rejects any later use (MEM-5). There is no
`out` mode in v0.1.
**Evidence.** Models write Rust's borrow spelling reliably, and unfamiliar notation lowers their
accuracy (F1, F7). Second-class borrows keep TD-010's locality, since each function is checked
alone, and adopt the declared dependence of Swift's non-escapable views (F11).
**Consequences.** + No lifetime syntax; local checking; familiar tokens. − Long-lived borrowed
structures need ref structs, arenas or indices. Closures cannot return borrows of their captures
(MEM-25).
**Revisit if.** E4 finds coverage below 95% without `unsafe`. TD-010's fallback still applies.

### TD-036: Effects: default `[trap]`, no destructor effects

**Status:** Accepted, provisional. Supersedes TD-011's rule that a missing clause means no effects.
**Decision.** No clause means `[trap]`, and `effects []` means none (EFF-3). `Drop.drop` has no
effects, and freeing memory is not an effect (EFF-12). Effect arguments are always inferred
(EFF-8). Holes are exempt from effect checking (HOL-4). Volatile access and inline assembly
without `pure` are `io` (EFF-17). Interrupt handlers and compile-time code have fixed limits
(EFF-19).
**Evidence.** Nearly every function can trap through arithmetic or indexing (TYP-6). Requiring
`effects [trap]` everywhere would make its omission the most common error (P3). Tracking
destructor effects would put `alloc` and `io` on almost every generic function.
**Consequences.** + `effects []` is a short, checked promise. − Version 0.1 does not prevent an
interrupt handler from freeing heap memory (KNOWN_LIMITATIONS.md).
**Revisit if.** E2 shows that models omit `alloc` or `io` far more often than expected.

### TD-037: Allocators are type parameters

**Status:** Accepted, provisional. Supersedes the capability proposal of TD-011, so E5 is not needed
in its planned form.
**Decision.** An allocator is a value of a type that implements the unsafe trait `Allocator`
(MEM-26). Containers take `ref A: Allocator = Global` (MEM-27). A container with a borrowed
allocator is a ref type and cannot outlive the allocator. Allocating requires `alloc`, and `try_`
operations fail instead of trapping (MEM-28).
**Evidence.** Rust's allocator API and Zig's explicit allocators (§2.3, §2.4) need no hidden
context, and arena safety then follows from the ordinary dependence rules.
**Consequences.** + No new mechanism. − Code that uses an arena passes it explicitly.

### TD-038: The failure channel

**Status:** Accepted, provisional. Refines TD-012.
**Decision.** `fails E` comes before `effects` and `->`, which keeps the grammar LL(1) when a
function type is a result (SYN-9). `E` is any named, escapable type (SYN-10, ERR-1), so an error
can carry data. `try` covers failing calls and never converts error types (ERR-4, ERR-5).
Conversions are written with `catch` (ERR-6). `Result` stores outcomes (ERR-7). Discarding a
result must be explicit (ERR-9).
**Consequences.** + Every conversion is visible. − More `catch` lines where modules with
different error types meet.

### TD-039: Operator precedence is a partial order

**Status:** Accepted.
**Decision.** An operator combination is accepted without parentheses only if C, C++, Rust, Go,
Java, Python and Swift read it the same way and compilers do not warn about it (SYN-26 to SYN-30).
That excludes `a & b == c`, `not a == b`, `a and b or c`, `a << b + c` and `a < b < c`, which are
syntax errors with hints.
**Evidence.** P11, and GCC's `-Wparentheses` and `-Wlogical-not-parentheses`, which exist because
these combinations are misread.
**Consequences.** + A class of precedence bugs cannot be written, and the parser enforces this on
unfinished programs. − More parentheses in bit manipulation.

### TD-040: Surface syntax

**Status:** Accepted, provisional. Refines TD-004.
**Decision.** Generic arguments in brackets (SYN-36). Paths with `.`. Construction by calls with
named arguments, and no brace literals (SYN-34, SYN-35). Blocks are statements, and functions
return with `return` (SYN-15). `match` gives a value only as an initialiser (SYN-20). A
conditional operator `?:`, and `orelse` and `catch` binding loosest (SYN-31, SYN-32). Closures with
explicit capture lists (SYN-37). Attributes `@name(..)`. Enforced naming conventions (SYN-46).
Look-alike tokens from other languages are reserved and rejected (LEX-18).
**Evidence.** E1 (familiar tokens cost no more), F7 (confusion between similar languages), and the
LL(1) requirement of TD-004, which `opspec.py check` confirms.
**Consequences.** + One way to write each construct. − Rust habits such as tail expressions,
struct literals, `?` and `as` are errors, each with a hint.

### TD-041: Acyclic module imports

**Status:** Accepted, provisional. Resolves the open question of TD-029.
**Decision.** Modules within a package import each other without cycles (MOD-6). Types that refer
to each other share a module.
**Evidence.** A fixed order for checking and rebuilding (TD-018). Go forbids package import
cycles. E8 has not been run.
**Revisit if.** E8, or real code, shows the rule forces unreasonably large modules.

### TD-042: Traps end the process

**Status:** Accepted. Refines TD-012.
**Decision.** A trap ends a hosted process after writing a report, and calls the trap handler in a
freestanding program (ERR-12). Nothing unwinds, and no destructor or deferred block runs. Traps
are deterministic across build modes (ERR-13). Locks need no poisoning (CON-22). Tests isolate
traps (ATT-5).
**Consequences.** + No exception-safety discipline and no hidden control flow. − Hosted servers
contain faults at the process level.
**Revisit if.** Hosted programs need recovery inside the process. Opt-in unwinding is the
candidate.

### TD-043: Closed attributes; derive only

**Status:** Accepted, provisional. Narrows TD-009 for v0.1.
**Decision.** Attributes are the closed set of ATT-1. `@derive` is the only generated code, and it
is materialised by `opc expand` (CMP-8). User-defined generators through typed reflection remain
planned. They need the compiler's syntax-tree interfaces, which arrive in Phase 3 and later.
**Consequences.** + Nothing is generated invisibly. − No user-defined derives in v0.1.

### TD-044: Holes

**Status:** Accepted, provisional. Refines TD-032.
**Decision.** A hole is `todo()` or `todo("note")`, an expression of type `never` (SYN-39, HOL-1).
Holes are reported with their expected type, allowed effects and names in scope (HOL-2). They are
exempt from effect checking, and builds that produce artifacts reject them (HOL-4). Type and block
holes are deferred.
**Evidence.** A call-shaped hole resembles forms models already know, such as Rust's `todo!()`, and
needs no new token. F6 shows the value of reporting what a hole needs.

### TD-045: Contracts in v0.1

**Status:** Accepted, provisional. Refines TD-030.
**Decision.** `requires` and `ensures`, with `result` and `old` (CTR-1 to CTR-4). Contract
expressions have no effects but `trap` (CTR-2). They are checked in every build unless proved
(CTR-5, CTR-8). Implementations inherit their trait's contracts (CTR-7). Loop invariants, type
invariants and quantifier syntax are deferred, although TD-030 had asked for invariants in
Phase 2.
**Revisit if.** The verifier tier starts, after Phase 11.

### TD-046: An executable specification

**Status:** Accepted. Implements TD-033.
**Decision.** The grammar file is normative and checked to be LL(1). Rules carry identifiers,
are defined once and are cited consistently. Examples state the diagnostic they must produce.
Prefix tests state the exact next-token set. Code blocks in chapters state a verdict
(`// rejects: RULE` or `// accepts`). An independent parser, Lark with LALR(1), parses every
example. The Phase 4 compiler's conformance suite will run the same blocks and check the
verdicts.
**Consequences.** + `opspec.py check` catches drift between the grammar, chapters and examples.
It caught such drift several times while Phase 2 was being written. − Each change to the
specification must keep the checks passing.

### TD-047: Hidden and bidirectional control characters

**Status:** Accepted.
**Decision.** Comments and literals must not contain invisible controls or bidirectional
controls (LEX-21).
**Evidence.** The "Trojan Source" attack (CVE-2021-42574) uses them to make code display
differently from how it compiles.


### TD-048: A provisional name, kept isolated

**Status:** Carried out by TD-191: the name is final.
**Decision.**
- The word Opoka appears in code only through a fixed set of spellings, which a rename replaces
  mechanically:
  - `opoka` in crate and package names, always as the prefix `opoka-` or `opoka_`;
  - `Opoka` in prose and in one constant per crate that prints the name;
  - `opc` for the compiler executable and `.op` for source files (TD-034).
- No identifier, file format field or protocol field depends on the name in any other way.
  OP-Bin's magic number and OP-JSON's schema identifier are defined once, in the representation
  specification.

**Consequences.** + A rename is a scripted replacement followed by a test run. − The prefixes have
to be kept consistent, which review checks.


### TD-049: A table-driven parser generated from the grammar

**Status:** Accepted. Refines the parser entry of ARCHITECTURE §3.2.
**Context.** The architecture planned a hand-written recursive-descent parser. Phase 2 made the
grammar normative and LL(1), and gave its reference parser exact expected-token sets and
prefix checking.
**Decision.** `opspec.py rust-table` exports the reference parser's LL(1) table as Rust source
(`opoka-syntax/src/generated.rs`). The compiler's parser runs the same algorithm on that table,
and builds a concrete syntax tree for the named rules, from which OP-Tree is built.
`opspec.py check` fails if the generated file is stale, and a Rust test compares the grammar's
hash. Beyond the reference, the compiler's parser recovers at item level (REP-7) and parses
fragments from any rule (REP-16). For the latter, EOF is in every FOLLOW set. That adds no
conflicts and changes no whole-file result.
**Evidence.** The conformance tests show the same first diagnostic and the same next-token sets
as the reference on all 109 example sources. A deliberate change to one hint was caught.
**Consequences.** + The parser cannot drift from the grammar, its diagnostics are the
specification's own, and prefix checking (P5) costs nothing extra. − Error recovery is coarser
than a hand-written parser could make it, at item level only.

### TD-050: The canonical printer and how comments attach

**Status:** Accepted. Implements CAN-1..12 and REP-3, REP-6 and REP-19.
**Context.** Canonical form must be unique (CAN-1) and printing must lose nothing (REP-19), comments
included. A formatter that keeps comments between tokens, as most do, cannot guarantee that a
printed tree parses back to itself, because a comment's position is not part of any node.
**Decision.** Comments attach by five rules that look only at tokens and node spans (REP-3): a
trailing comment goes to the outermost attachable node that ends on its line, a leading comment to
the outermost one that starts at the next token, an end comment to the block or body whose closing
brace follows, and anything else, such as a comment inside an expression, to the innermost
attachable node around it. The printer writes each comment where the same rule finds it again:
leading comments on lines of their own before the node, trailing comments at the end of the line
after any `,` or `;`, forcing a line break before any other token, and end comments before the
closing brace. Layout follows Oppen's and Wadler's pretty printers: groups are decided from left to
right, and a call that hugs its closure argument is decided by its first line alone (CAN-6). The
printer appends operations to one flat list instead of building a document tree, so layout takes
linear time and no recursion (TD-051). Blank lines are recorded as empty lines between list
elements, so a separator alone on a line is not mistaken for one. EFF-4's effect order is applied
when the tree is built, so the tree, not only the text, is canonical (REP-6).
**Evidence.** On all 72 parsing sources of the specification, and on 9,000 generated expression,
pattern and type trees and 3,000 generated statement trees with comments in random places,
printing then parsing reproduces the tree, and printing is a fixed point. Changing all layout of
the examples (every gap between tokens a space, or a line break) leaves their canonical text
unchanged. Deliberate bugs in operator levels, operator spacing, the line-suffix rule, the
end-comment rule and the choice of trailing node were each caught by the tests. The first printer
built document trees; its flat replacement was compared with it on 70,072 trees. They differed on
33, where the new output follows CAN-6 more closely. Reading all the differences also exposed a
look-ahead bug in the replacement, now covered by a test.
**Consequences.** + `opc fmt` exists, and every tool that edits code can print it the same way.
− A comment written inside an expression moves in front of its statement. − Lines with no list to
break may exceed 100 columns, as long strings do.

### TD-051: Nesting limits and the stack budget

**Status:** Accepted. Implements REP-20.
**Context.** Every tool that walks a tree recursively can be made to overflow its stack by a program
that nests deeply enough, and an overflow kills the process without a diagnostic. The first
implementation did this on a tree 256 nodes deep. Measured in an unoptimised build, the printer
needed 6 MB, because one function handled all 106 kinds and paid for the locals of every one at
each level. The tree builder needed 30 KB per nested parenthesis, because each passed through every
expression rule of the grammar, and no limit on the *tree* could see those parentheses.
**Decision.** Two limits that depend only on the language, not on how a tool is built: trees are at
most 256 nodes deep and brackets nest at most 256 deep. In the compiler:

- Every pass must handle a tree at the limit within **1 MB of stack in an unoptimised build**. 1 MB
  is the default for the main thread on Windows, the smallest of the systems the compiler is for.
- Recursion follows the tree and nothing else. The builder passes over single-child rules and
  grouping parentheses in a loop, the printer writes to a flat list, and trees are dropped
  iteratively.
- Recursive functions are small, one per kind, and return boxed nodes.

**Alternatives.** *Growing the stack* (the `stacker` crate, as rustc does) hides the cost, needs
platform-specific unsafe code and leaves other tools exposed. *A higher limit*, 1,000, would need a
stack of 3 MB or more. *A limit on open grammar rules*, which this decision replaces, is meaningless to
a tool that does not use this grammar.
**Evidence.** In the unoptimised build no pass needs more than 0.7 MB at the limit, and in the
release build 0.3 MB. A test runs parsing, building, printing, both codecs, the canonical check
and hashing on a 1 MB stack for 19 shapes of nesting, each as deep as it is accepted, and checks
that deeper ones, up to 20,000 levels, get a diagnostic. Python's and JavaScript's standard JSON
parsers read the OP-JSON of the deepest tree (513 levels) with default settings; jq 1.7 does not,
since its own limit is 256.
**Consequences.** + No input can crash a tool that follows the limits. − A chain of more than about
250 operators or calls must be split with `let`, or use a loop or a table. The diagnostic says so and
points to the statement.

### TD-052: Fixes that have been tried

**Status:** Accepted. Implements PRO-10 and P12.
**Context.** A diagnostic that says what to write saves a model a round trip, and one that suggests
something wrong costs more than none. The first version searched for any change of one token that
made a program parse. It offered to remove `unsafe`, and to end a statement in the middle of
`a & 1 == 0`.
**Decision.**
1. Where a hint recognises the spelling of another language (chapter 03 §10), the fix is an exact
   rewrite. If there is none, the hint stands alone.
2. Elsewhere a search tries repairs of one token: inserting, removing or replacing a token that gives
   the text its structure, a missing keyword, or two neighbours exchanged. In indented text, the
   columns say which brace is missing. Keywords are never removed.
3. Every fix is tried. After a rewrite, the parser must get past the error. After a searched repair, the
   item must have fewer problems than before, counting rules of form. That discards `a; 1 == 0;`,
   which parses and breaks ERR-9.
4. A fix is graded `auto` only if nothing else in Opoka is possible. The type rules help: `bool` has no
   bitwise operators, so `(a & b) == c` is the only reading of `a & b == c` that has a type. Where C and
   Go group operators differently, both ways are offered and neither is `auto`.
5. The effort per module is limited by a count of tokens, not by time, so results are reproducible.

**Evidence.** 49 of the 72 invalid examples in the specification get an exact rewrite, and a test pins
each. To measure the search, 16,410 programs were made from the specification's own by damaging one
token that carries structure (`opoka-syntax/tests/repairs.rs`, `OPOKA_FUZZ=20000`). The first fix restores the original
in 72.1% and one of the three in 77.9%. For deleted tokens it is 82.0% and 90.2%, for two exchanged
neighbours 43% and 50%. The first version restored 37%, measured with a harness that also counted
some losses that cannot be undone. In Phase 5, with more hints and examples, it is 52 of 78 examples, 71.7%
and 77.4%.
**Limits.** The damage is random. Which mistakes models make, and how often, is not known here, and
only E2 can tell. The list of foreign spellings comes from the languages models know best
(RESEARCH.md F1, F7), not from counting.
**Revisit if.** E2 shows common mistakes without a fix, or fixes graded `auto` that change the meaning.

### TD-053: Dependence through a borrow

**Status:** Accepted. Extends TD-035.
**Context.** `-> T in p` ties a result to the argument for `p`. For a method, that argument is a borrow
created for the call, so the result keeps the receiver borrowed. That is right for `v.get(i)`, which
returns something that `v` owns. It is wrong for a parser that returns a piece of its input: with
`&mut self` in the signature, a caller could hold only one piece at a time.
**Options.** (a) Leave it, and let parsers return positions. (b) Named lifetimes, the fallback of TD-010.
(c) Split a value's dependence into named parts. (d) Let the clause name what a borrow leads to.
**Decision.** (d): `in *p`, for a parameter `p` of type `&T` or `&mut T`. The result depends on what the
referent depends on and not on the loan (MEM-18). In the callee, the value must come from there: a
copy of a view that `self` holds, never a new borrow of what `self` owns (MEM-19).
**Evidence.** E4 (docs/research/experiments/e4-ownership) sorted the 11,444 signatures and types with a
borrow in 27 `no_std` crates. Opoka could express 92.0%, below the 95% of H3. 823 functions, 29% of those
whose result borrows, need exactly this. With it, coverage is 99.2%.
**Consequences.** + Zero-copy parsers and iterators work, with one character and no lifetime names.
+ Checking stays local. − A value still has one dependence, so 1.1% of the signatures keep more alive
than Rust would. − Associated types that are borrows, such as an iterator's item, still need a rule.
Option (c) would cover the first, and can be added later without changing programs.
**Revisit if.** Porting real parsers in Phase 6 shows that a single dependence is too coarse.

### TD-054: Recovery, and codes that are rules

**Status:** Accepted. Implements REP-7, PRO-8 and PRO-9.
**Context.** The parser resumed at the next item after an error. One bad method hid all the others in its
`impl`, and a model saw one error per round.
**Decision.** Parsing resumes in the innermost list that is open: at the next statement, member or item.
The state between two elements of a list is a prefix of the parser's stack, so going back is a
truncation. Where the text is indented, columns decide where an element with an unclosed bracket ends.
A declaration with an error becomes one error node with an address of its own, and its neighbours keep
theirs. The first error is always the one the reference reports.
Diagnostic codes are the IDs of the rules they enforce, such as `SYN-16`. `explain` returns the rule.
**Evidence.** On the damaged programs of TD-052, one mistake gives 1.05 messages, and 99.6% of the other
declarations keep their address and hash. The Rust parser and the reference agree on the first
error, the tokens and the possible next tokens of 60,000 damaged programs. A module of 54,000 lines with
548 errors is checked in 1.0 s, and without errors in 0.4 s.
**Consequences.** + Several errors are repaired per round, and a model resends one method instead of a
block. − Rule IDs can never be reused for something else.

### TD-055: How a batch of edits is applied

**Status:** Accepted. Implements REP-16 to REP-18 and PRO-13 to PRO-15.
**Context.** A model writes several edits from one view of a program. If each address referred to the
program after the previous edit, the model would have to calculate how its own edits move things.
**Decision.** Every address in a batch refers to the modules before the batch. Edits that touch the same
place are refused. A batch is applied completely or not at all, and all refusals are reported at once.
What refuses a batch is structure: a target that does not exist, new text that does not parse, or two
declarations with one address. Other problems, such as an undefined name, are reported in the result,
because the next batch may solve them.
**Evidence.** Writing every declaration and more than 3,500 nodes of the examples back in place changes nothing,
and 3,000 random batches never crash or lose text.
**Consequences.** + The order of edits in a batch does not matter. − Two changes inside one statement have
to be written as one edit.

### TD-056: The AI Interaction Protocol

**Status:** Accepted. Implements TD-020 and chapter 14.
**Context.** An agent needs questions answered and changes made, whatever model it uses and whatever
runs it.
**Decision.** JSON-RPC 2.0, one message per line over standard input and output. The server keeps modules
in memory and touches neither files nor network. One table in the server lists the methods; it checks
parameters, and `describe` turns it into JSON Schema, from which bindings for any agent framework can be
generated. Unknown parameters are errors. Every check says what it did not check.
`opc call METHOD` runs any method from a shell, for agents that have only that.
**Alternatives.** *The Language Server Protocol* serves editors: it addresses text by position, and has no
notion of a hole, a tree or a batch of edits by address. An LSP server can be built on this one (Phase 10).
*The Model Context Protocol* changes with its vendors; a bridge to it needs only `describe`.
**Evidence.** Five conversations in `specification/protocol/` are played by a Rust test and by a Python
client that shares no code with the server, and all 83 responses match. A test holds the chapter's
table of methods against the server's.
**Consequences.** + Any language that can start a process can use the compiler. − One client per server:
sharing a workspace between agents is left to whoever starts them.

### TD-057: HIR is a tree of its own

**Status:** Accepted. Refines TD-014.
**Context.** Phase 1 planned HIR as the syntax tree with tables beside it. Checking adds much that no one
wrote: coercions, borrows of receivers, dereferences, calls behind operators, handlers of failures.
**Decision.** The type checker builds a second, typed tree. Each of its nodes carries the span of the syntax
node it comes from, so every diagnostic still names what the author wrote.
**Alternatives.** *Tables beside the syntax tree* need a rule for every reader about what is implied at each
node, and the two get out of step.
**Consequences.** + Lowering has one simple case for each kind of node. + Nothing is decided twice. − The tree
exists twice in memory while a function is compiled.

### TD-058: Generic code is checked once and compiled for each use

**Status:** Accepted.
**Decision.** Types, effects and ownership are checked on the generic function (TYP-36), with a control-flow
graph in which parameters stand for themselves. For running, the function is lowered again for each set of
arguments, so no code is shared between types and no type information exists at run time. What the library
cannot write in Opoka, such as reading memory, is declared `extern "intrinsic"` in the library and
implemented once in the interpreter and once in each backend.
**Alternatives.** *Dictionaries passed at run time* make every generic call indirect. *Checking each instance*
reports a library's mistakes to its users.
**Consequences.** + A generic function that passes the check works for every argument that its bounds allow.
− Code grows with the number of uses; sharing equal code is work for Phase 6.

### TD-059: Derived implementations are Opoka code

**Status:** Accepted. Implements TYP-39 and CMP-8.
**Decision.** `@derive` builds the syntax tree of an ordinary `impl`. It is checked, run and compiled by the
code that handles everything else, and `opc expand FILE` prints it.
**Consequences.** + No part of the compiler knows what `Clone` or `Format` do. + A model can read what was
generated, and copy it when one method has to differ.

### TD-060: Ownership as a flow analysis over layers

**Status:** Accepted, provisional. Implements TD-035 and chapter 05.
**Context.** A borrow can lead to a value that holds further borrows, as in `&mut Cursor`. Storing through it
changes what the cursor depends on, but not what the borrow itself depends on.
**Decision.** The check runs on the control-flow graph. For each local it knows, at each point, on which loans
the value depends, in layers: the first for the borrow itself, the next for what is behind it. A loan is live
while something that depends on it is still used. A `ref struct` has one dependence for all it holds
(MEM-17). Closures are checked before the function around them, and tell it which captures they store where.
**Alternatives.** *Lifetime variables for each type*, as in Rust, solve one set for the whole function, which
forgets the order in which a variable gets its values. *A check on the tree* cannot follow jumps.
**Evidence.** 20 examples with verdicts in chapter 05, 99 further cases, the library and all example programs.
On 230,000 random functions, every difference from Rust's checker is explained (TD-067).
**Consequences.** + No lifetimes in the text, and no function is refused for a borrow that a variable held
before. − Two borrows in one struct keep each other alive (measured in E4: 1.1% of signatures).

### TD-061: Effects are checked, then forgotten

**Status:** Accepted. Implements chapter 06.
**Decision.** Effects exist in types and signatures. The control-flow graph has none, so they cost nothing at
run time (EFF-20). `&fn(..)` is a type of its own: a pointer to whatever can be called, and a function for
calling it. It accepts any function or closure whose effects are within its own.
**Consequences.** + Effect parameters never multiply code. − A graph alone does not say which effects it has;
the optimiser has to read them from the signature.

### TD-062: The interpreter defines the meaning

**Status:** Accepted. Implements TD-008 and TD-023.
**Decision.** The interpreter runs the control-flow graph on a memory in which every access is checked: an
address holds the number of an allocation, so leaving or outliving one is noticed. Constants, array lengths
and the initial values of statics are calculated by it, on demand, in at most 100 million steps. The native
code takes the bytes of constants from there. Where native code and interpreter differ, the native code is
wrong.
**Evidence.** 83,150 generated checks of integer and float arithmetic at every width against exact values from
Python, in both modes.
**Consequences.** + `opc run` finds undefined behaviour in unsafe code. − It runs 30 to 40 million steps per
second, about 200 times slower than native code.

### TD-063: Cranelift compiles MIR directly, for now

**Status:** Superseded by TD-070 and TD-071 (Phase 5): Cranelift now compiles LIR. What this record says
about traps, debug information and the version still holds.
**Decision.** The first backend translates the control-flow graph of each instance to Cranelift's own
representation. Opoka's layouts and calling convention are decided before that: small values in registers,
others by pointer, and a flag for functions that can fail. A trap calls one function of the library with the
text and the position, and the process ends without unwinding (TD-042). Debug information holds functions,
lines and unwinding, so debuggers show source and call stacks.
**Alternatives.** *LIR first* would have delayed running programs by a phase, and its design gains from knowing
what the backend needs.
**Evidence.** On three small loops, native code takes 2.7 times as long as C at `-O2`, with every overflow and
index checked (`benchmarks/`).
**Consequences.** + Programs run natively now. − No optimisation of Opoka's own yet; variables are not visible
in debuggers. Version 0.138 is used, because 0.139 needs a newer Rust than 1.97.

### TD-064: The system's C compiler links

**Status:** Accepted, provisional. Implements TD-016.
**Decision.** `opc build` writes one object file and calls `cc` (or `$CC`) to link it with the C library, whose
`write`, `malloc` and `exit` the library uses. Any warning of the linker is an error. `opc build --object`
stops before that, for use from C.
**Consequences.** + Right on every system that has a C compiler. − `opc build` needs one; `opc run` does not.

### TD-065: What is kept between runs

**Status:** Accepted, provisional. Carries out TD-018 in a simpler form.
**Context.** TD-018 planned memoised queries for each declaration in memory. `opc` is mostly started anew for
each check, so what counts is what survives on disk.
**Decision.** Two things are kept in the user's cache directory, by the BLAKE3 hash of everything that they
depend on. First, that a module is correct, for its text and the interface hashes of all other modules. Second,
the machine code of a function, for its representation in Cranelift. Problems are not kept, because a module
with problems is about to change. The version of the compiler is part of every key. The store touches only
files that it has named itself, and removes what has not been used for 30 days.
**Alternatives.** The crate *salsa* keeps results in memory within one process, and does not write them to disk.
**Evidence.** A package of 151 modules and 27,753 lines is checked in 0.68 s the first time, and in 0.29 s after a
change to one function. Most of that is parsing.
**Consequences.** + Builds are the same bytes with and without the store, which a test checks. − Within a changed
module, everything is checked again.

### TD-066: Type parameters have a known size

**Status:** Accepted. Extends TYP-41.
**Context.** `Box[dyn Tr]` is an ordinary type with a type argument. If any type parameter could be `dyn Tr`, a
generic function that passes its check could fail when it is compiled for one use, which TYP-36 rules out.
**Decision.** Only the parameters of `Box`, `Ptr` and `PtrMut` accept `dyn Tr`, because they lead to a value and
never hold it. A function that would return one, such as `into_inner` on a `Box[dyn Tr]`, is refused.
**Alternatives.** Rust's `?Sized` lets each parameter choose, with a marker that most people never learn.
**Consequences.** + One rule without a marker. − A library type of a user cannot hold trait objects itself; it
holds a `Box` of one.

### TD-067: Rust as a second opinion

**Status:** Accepted. Extends TD-027.
**Context.** The people who write a check also write its tests, and forget the same cases in both.
**Decision.** Two tools write random functions in Opoka and Rust at once. `borrows.py` compares which functions
the two ownership checks refuse. `behaviour.py` runs the accepted ones in the interpreter, as native code and
as Rust, with a checksum of everything that is read or destroyed, in order.
**Evidence.** The first runs found what 90 hand-written cases had missed: `[a, a]` moved one value twice and was
accepted, and three kinds of correct code were refused. Since then, no unexplained difference in
230,000 functions, and 15,739 functions that ran did the same in all three. Four known differences are
allowed for, each by asking Rust again about a form that means the same, or by asking its coming checker.
**Consequences.** + Where the languages mean the same, Rust's years of use count for Opoka too. − It says nothing
about what only Opoka has: effects, linear types and failures.

### TD-068: Running code for an agent

**Status:** Accepted. Implements PRO-20 and PRO-21, extends TD-056.
**Decision.** `run` and `test` use the interpreter, never machine code. The program has no files, network, clock
or environment, its input is in the request, and steps and output are limited. The response says how it ended:
returned, failed, trapped where, broke which rule of unsafe code, or took too many steps.
**Consequences.** + An agent can run what it has just written without a sandbox. + The same request always has the
same response. − Programs that call C functions other than the library's cannot run this way.

### TD-069: Fixes that follow from types

**Status:** Accepted. Extends TD-052.
**Context.** Most mistakes that parse are about types: a borrow too many, a number of another width, a method
that is called something else in other languages.
**Decision.** The type checker offers a fix where it knows both types and the text. It is graded `auto` only if
nothing else could be meant and nothing is lost: `x.as_str()` for a `String` where a `str` is expected, `var`
for a variable that changes, `fetch_add_wrapping` for `fetch_add`. A conversion that can lose something, such as
`u8.truncate(x)`, is `review`.
**Evidence.** `opoka-protocol/tests/fixes.txt` has a program before and after `opc fix` for each kind.
**Consequences.** + `opc fix` repairs programs of several mistakes in one go. − Which mistakes models really
make is unknown until E2, so the list comes from other languages and from writing Opoka.

### TD-070: Two representations of our own

**Status:** Accepted. Carries out TD-014.
**Context.** After checking, a program needs a form in which ownership can be followed, and one in which machine
operations can be optimised. The directive asks to compare LLVM IR, MLIR and own designs.
**Decision.** MIR, a graph over places with Opoka's types, is what ownership checks and the interpreter use. LIR,
SSA with block parameters and machine types, is what the optimiser and the backends get. `docs/IR.md` is the
reference for both.
**Alternatives.**

| What is needed | LLVM IR | MLIR | LIR |
|---|---|---|---|
| Every value is a definite one, so that a transformation is right or wrong by simple rules | `undef` and `poison`, which spread, and `freeze` | up to each dialect | yes |
| Ways that join | φ-nodes | block parameters | block parameters |
| What Opoka knows: exclusive borrows, valid ranges, effects | `noalias`, `range`, `memory(..)`; no place for `alloc`, `io` or `block` | own attributes, which its passes do not know | facts, and `may [..]` |
| Low-level operations: volatile, orders, address spaces, assembly | yes | in the LLVM dialect | yes |
| Without other software | a C++ library, or text for an installed Clang | a C++ library of the same size | 3,600 lines of Rust |
| The text stays readable for later versions | changes with LLVM | changes with MLIR | has a version of our own |

Neither can take the place of MIR: ownership is about places and moves, which SSA no longer has. LLVM IR stays
the planned way to LLVM as a *backend* (TD-015): LIR is written so that each operation has a counterpart there.
**Evidence.** All programs compile from LIR, and do what they did before. Building a test file of 12,000 lines takes
1.03 s, and took 1.00 s without LIR.
**Consequences.** + The backend became smaller and knows nothing of Opoka. + Optimisations are written once. −
Everything that LLVM has done for years has to be written, or borrowed through its backend.
**Revisit if.** GPUs become a goal; then MLIR is a target to translate LIR to.

### TD-071: Slots first, then values

**Status:** Accepted.
**Decision.** `opoka-lower` gives every local a slot in memory. A pass of its own, `promote`, then finds the parts of
slots whose address stays inside the function, and makes them values with block parameters.
**Alternatives.** *SSA while lowering*, as Cranelift's frontend offers: every place that handles a struct then has to
know which parts are values.
**Consequences.** + Lowering has one simple case for each statement, and is right without `promote`. + Structs, tuples
and enums that nobody takes the address of need no memory. − Lowering writes 1.7 to 2.7
times as many instructions as remain (measured on the test programs).

### TD-072: Verifying always, and testing the verifiers with damage

**Status:** Accepted. Extends TD-027.
**Context.** A mistake in a compiler shows up as a strange program, far from its cause. A verifier only helps if it
runs, and if it finds what it claims to.
**Decision.** MIR is verified twice and LIR twice for each function, in released compilers too. Each rule has a
number and one meaning. Tests take the graphs of real programs, damage them in every place where a kind of
damage is possible, and demand that the rule for this kind finds each one.
**Evidence.** 20,852 damaged graphs of 11 kinds and 67,761 damaged functions of 18 kinds are all found. 400,000 damaged
texts of LIR neither crash the compiler nor get past the verifier with something that Cranelift refuses for a
reason that is not documented. Verifying 63,546 instructions of LIR takes 12.5 ms, about 1% of the build each time.
**Consequences.** + A wrong pass is caught where it goes wrong. During this phase the LIR verifier found a mistake in
`promote` on its first day. − A verifier says that code is well formed, not that it does the right thing. The
comparisons with the interpreter and with Rust are for that.

### TD-073: Facts are tested while programs run

**Status:** Accepted.
**Context.** Facts such as "this pointer is not null" let an optimiser do more. One that is wrong gives wrong code,
much later and somewhere else.
**Decision.** Facts are made in one place, from types alone. `opc emit --test-facts` writes the program with a test
for each of them, and the tests run every program that way. Memory that can change behind a shared borrow
(`Interior`, `Volatile`) gets no fact that this would break.
**Evidence.** With threads, this found that two functions of the library borrowed the content of `Interior` and
`Volatile` as if it could not change. Both make pointers now. Facts that are made wrong on purpose are found.
**Consequences.** + Phase 6 can rely on facts. − `noalias` alone cannot be tested this way.

### TD-074: How functions pass values

**Status:** Accepted, provisional. Opoka's own convention is not stable (chapter 11).
**Decision.** Values of one or two scalars travel as scalars, others by the address of memory that belongs to the
callee. Failing is a flag that is returned first; the result follows if it is one scalar, and the error goes
through a hidden pointer. The rules are applied when LIR is made, so every backend gets the same signatures.
`extern "c"` follows the platform's C ABI (TD-107).
**Consequences.** + `Option[u32]`, views and fallible results need no memory.

### TD-075: The system's assembler makes inline assembly

**Status:** Accepted. Implements HW-3.
**Context.** Cranelift takes no assembly, and an assembler for each processor is a project of its own.
**Decision.** Each block becomes a small function that saves what it must, loads the operands into the registers that
were asked for, runs the instructions, and stores the results. `cc` assembles it with the program. Operands,
registers and options are checked before that, so that messages are about Opoka and not about generated text.
**Alternatives.** *Encoding by a library* such as iced: only for one processor, and not for the text of programmers.
**Consequences.** + Every instruction that the assembler knows. − Each block costs a call and a few moves on the
Cranelift path. LLVM will take the same operation inline. − Only x86-64 so far, and not in the interpreter.

### TD-076: Orders of atomic operations

**Status:** Accepted. Implements CON-15 to CON-18.
**Decision.** Orders are ordinary values in Opoka, and constants in LIR. Where only the running program knows one,
LIR says `seq_cst`, which allows nothing that another order forbids. The checker refuses orders that an
operation cannot have if it can see them. `compare_exchange` *fails* with the value that it found, so the
language's own way of handling failures applies and nobody forgets to look.
**Consequences.** + One set of rules for atomics and all other values. − Inside `Atomic`'s methods the order is unknown
until they are inlined (Phase 6). − Cranelift makes every atomic operation `seq_cst` in any case.

### TD-077: Everything has a limit that is said

**Status:** Accepted. Extends TD-051.
**Context.** A static of 5 GB stopped the compiler, and an array of 5 GB on the stack got a slot of 0.7 GB, because its
size was cut to 32 bits. Both programs are legal and harmless to look at.
**Decision.** One value, all data of a program, and all memory of an interpreted program have at most 1 GiB each.
What needs more gets a message at compile time, or the trap that the language has for it: `out of memory` or
`stack exhausted`. Machine code touches large frames page by page, so that a stack that overflows always reaches
the page that guards it.
**Consequences.** + No program can stop the compiler this way, and a program that an agent runs cannot take all of a
machine's memory. − Programs with statics of more than 1 GiB need another way to get memory.

### TD-078: What functions may do follows from their code

**Status:** Accepted. Refines TD-061.
**Context.** LIR first took `may [..]` from declarations. A listing of the smallest program, which was run on
Windows, showed that this is wrong: `Formatter.write_str` is declared without effects, and calls the function that
writes to the screen. The library counts that effect where the output is provided (TYP-24), which is right for the
language. An optimiser that believed it could have moved output past an access to a device.
**Decision.** Lowering computes the effects of all functions from their instructions and calls, as the least set that
fits. A call through a pointer counts every function of the same types whose address is taken. The verifier checks
the result (LIR-10), also after each pass.
**Alternatives.** *Declaring the effect in the library*: every method that formats a value would need a parameter for
the effects of its output. *Marking the exception*: the next one would be missed in the same way.
**Evidence.** For 3,209 functions of all test programs, the effects that Opoka's checker accepted cover what the code
does. 645 lists from which one effect was taken away are all found.
**Consequences.** + LIR says less than declarations allow and never less than what is true. + The effect checker has an
independent test. − A new address of a function can make other calls through pointers less precise.

### TD-079: Rules are data, and only a proof admits one

**Status:** Accepted. Carries out part of TD-026.
**Context.** Algebraic simplification consists of many small cases, and each can be wrong for a few numbers only, which tests
easily miss. Rules are also what a language model can propose most easily.
**Decision.** Rules are lines of text in `rules.txt`. One engine reads, matches and evaluates them, and writes the question
whether one is wrong for an SMT solver, for each combination of widths from 8 to 128 bits. `rules.proved` has the
fingerprint of each text that was proved. A test compares both, and tries all numbers of 8 bits. Rules from a file are
proved when they are used. If a question is too hard, it is asked once for each number that a constant can be.
**Alternatives.** *Rules in Rust*: a proof would be about another text than the one that runs. *Alive2*: works on LLVM IR.
*The solver as a library*: a large dependency for something that a build only needs with rules from outside.
**Evidence.** 172 rules are proved, in about four minutes. Ten wrong rules are each refused with numbers.
**Consequences.** + A rule from anywhere is as safe as one of ours. − Only whole numbers so far; what concerns floats, pointers
and two results is Rust, and tested. − Whoever changes a rule needs Z3.

### TD-080: One walk instead of an e-graph

**Status:** Accepted. ARCHITECTURE §5 planned an acyclic e-graph.
**Decision.** `simplify` goes once through the tree of dominators. Each operation is calculated, rewritten by the first rule
that fits, or found in a table of what has been calculated on every way there. What a branch has tested is in the
same table for the blocks behind it.
**Reasons.** An e-graph keeps all forms and chooses at the end, which pays off when rules lead to several good forms. Ours each
lead to a simpler one. Both backends choose instructions again anyway, Cranelift with an e-graph of its own. The walk is
short enough to be read, and it can use knowledge that holds only behind a branch, which an e-graph for a whole
function cannot.
**Consequences.** + 640 lines, a few milliseconds. − The first rule that fits is taken, and rules have to be written so that this
is right.

### TD-081: Blocks are copied by way of slots

**Status:** Accepted.
**Context.** Leading ways past tests, and later turning loops around, copies blocks. A value of such a block then has two
definitions, and SSA form has to be repaired.
**Decision.** The values that leave the block are stored in slots and loaded where they are used. Then copying is plain, and
`promote` turns the slots into values and parameters. The same is done for loads that become known (`memory.rs`).
**Consequences.** + One place in the compiler builds SSA form, and it is tested by every program. − A little more work for
the compiler.

### TD-082: Checks are removed by proof

**Status:** Accepted.
**Context.** Opoka checks indices and arithmetic in every build (P2). Leaving checks out in release builds would make programs that
are tested another program than those that run.
**Decision.** `ranges.rs` finds bounds of all numbers and proves which of two is smaller, with induction for loops. A check goes
only if it cannot fail. Its order and its report stay as they are otherwise.
**Alternatives.** *An SMT solver for each check*: seconds for each function. *Only LLVM's analyses*: they do not know our facts, and
Cranelift has none.
**Evidence.** 13 kernels take 1.09 times as long as in C with the same LLVM, with all checks that are left. Without `ranges`,
the code of Cranelift takes up to 1.43 times as long (`matrix`), and 1.02 times on average.
**Consequences.** + Safety costs little without a switch that turns it off. − What needs products or the contents of memory stays
checked.

### TD-083: Objects and summaries for memory

**Status:** Accepted.
**Decision.** A pointer has a set of objects that it can lead to: slots, what is behind each parameter, new allocations, and all the
rest. Each function has a summary of what it does through each parameter and which pointers it keeps. Functions are
optimised after those that they call, so summaries are there when they are needed. C functions are unknown, except
six whose names C reserves.
**Alternatives.** *Types as a hint*: two pointers of different types may lead to the same memory in Opoka (UNS-6 is about borrows,
not types). *A graph of all pointers of the program*: more exact, and slow for whole programs.
**Consequences.** + Borrows pay off: what is behind `&mut T` cannot change in other ways. − The analysis ignores the order of
instructions, so a pointer that is stored at the end of a function counts from its start.

### TD-084: Policies choose, and a log is a policy

**Status:** Accepted. Carries out TD-026.
**Decision.** Every choice without a proof is asked for with a key that names functions and places in the source. The usual answer comes from
a rule of thumb. All answers and reasons can be written down, and such a file can be given to the next build. The
optimiser asks only where every answer is right, and an answer that is none is reported and ignored.
**Consequences.** + A model, a search or a person can choose without being trusted. + A build can be repeated exactly.
− Keys contain places in the source, so a change of a file makes some of its keys old. − So far only inlining and
repeating are choices; the rest is decided by proof or always done.

### TD-085: LLVM makes release builds

**Status:** Accepted. Carries out TD-015.
**Decision.** `opoka-codegen-llvm` writes a module of LIR as LLVM IR in text, and Clang (16 or later) compiles it with `-O3`. It is
used for `--release`. Without a Clang, Cranelift makes the code and the compiler says so. No operation gets a flag that
could make `poison`, because the rules about it are subtle and many errors of LLVM came from them (RESEARCH §2.15).
**Alternatives.** *LLVM as a library*: needs its headers and one exact version. *Cranelift only*: 1.37 times the time of C
instead of 1.09. *C as output*: undefined behaviour of its own, and fewer facts.
**Evidence.** All 699 operations on 286,510 inputs, all test programs and thousands of random ones do the same through both.
**Consequences.** + Vectors, scheduling and more targets come with it. − Release builds take about twice as long as with Cranelift.
− A Clang has to be installed.

### TD-086: An allocation that nothing uses may be left out

**Status:** Accepted, provisional.
**Context.** Both LLVM and our own optimiser remove an allocation whose memory is not used. Then an operation succeeds that would
have trapped for lack of memory.
**Decision.** MEM-28 now says that whether there is memory is up to the machine and not to the program, and that an
implementation may leave out an allocation from `Global` that nothing uses.
**Reasons.** The result is one that a machine with more memory gives too. C++ and Rust allow the same. Without it, a `Box` that
never leaves its function would cost two calls.
**Consequences.** + Values can move into the stack frame. − A test that asks for too much memory has to use it.

### TD-087: A profile counts blocks and gives hints

**Status:** Accepted.
**Decision.** A program built with `--profile-to` counts how often each block of its unoptimised LIR runs. A build with
`--profile` marks blocks and functions as rare and branches as usually going one way. The file names the program by a
hash of its functions and their numbers of blocks, and does not fit another version.
**Alternatives.** *Samples from the processor*: no change of the program, but a tool for each system. *Counting ways instead of blocks*:
more exact, larger.
**Consequences.** + Nothing about a profile can change a result. − A profile has to be made again after each change.

### TD-088: A load says if it may read what nothing has written

**Status:** Accepted. Refines TD-070.
**Context.** LIR said that memory which nothing has written holds bytes that nobody knows. LLVM says that such a load gives
`undef`, which may be another number at each use. So a module of LIR that calculated with such a number could do
something else through LLVM: `(x + 1)^3 = x^3 + 3x^2 + 3x + 1` did not hold. No program of Opoka could show that, because
reading what is not initialised is undefined there (UNS-5), but optimisations rely on what LIR says.
**Decision.** Loads read what has been written, and reading anything else is undefined. A load that may read other bytes says
`unwritten`; each such load gives some number. The lowering uses it for the bytes between fields, and for parts that
only some variants of an enum have. In LLVM, `unwritten` loads are frozen, and all other values are `noundef`.
**Alternatives.** *Freeze every load*: right, but programs take 3 % more time on average, and `bodies` 34 %. *Say `written`
instead*: the same, but nearly every load would carry the word.
**Evidence.** The interpreter of LIR knows for each byte whether something has stored to it, and all test programs keep the
promise before and after they are optimised. It found all four wrong claims that were planted in the lowering and the
optimiser.
**Consequences.** + What LIR says holds through both backends, without a cost in time. + The optimiser may choose the unknown
bytes itself, so that a struct with gaps can move as a number. − A pass that moves a load has to remember the word;
the default in the code of the compiler is the safe one.

### TD-089: A guide of a few pages is part of the compiler

**Status:** Accepted.
**Context.** Nothing has learned Opoka from its training, so an agent has to learn it from what it is given. The specification
has 344 rules, which is too much for that.
**Decision.** `docs/GUIDE.md` says in about 2,500 words what one needs to write programs: one program with most things, rules
above all where Opoka differs from other languages, conversions, one program with less common things, and the library.
`opc guide` prints it, and the method `guide` returns it. Tests run both programs, and a test program uses every
function that it names.
**Evidence.** Three agents that had never seen the language got its first version by hand, and 36 of 36 small programs were
right at once (`docs/research/experiments/manual-checks`). That is no measurement of E2, and says nothing about large
programs. What they had to guess is explained now.
**Consequences.** + An agent needs one call to start. + What is hard to explain in the guide is a sign of a rule that is too
hard. − One more text that has to change with the language; the tests notice if it does not.

### TD-090: A type parameter for a callable takes borrows by itself

**Status:** Accepted. Changes TD-035, which wanted `ref F` for every type parameter that may stand for a borrow.
**Context.** In the second round of checks by hand, three of three agents repaired `fn each[F: FnMut(u32)](.., f: &mut F)`,
did not add the word `ref`, and gave `each` a closure that borrows. The guide said that `ref` is needed. It was the only
mistake that all of them made, and whoever writes such a function without `ref` sees no error until somebody calls it.
**Decision.** A type parameter of a function with a bound such as `Fn(..)` takes ref types without `ref` (TYP-30), and
canonical form omits the word there. A function that keeps its callable gives it the type `static F`, which stands for
all that `F` may be, but without borrows. If it forgets that, it is refused itself.
**Alternatives.** *All type parameters take ref types*: then `Vec[T]` in a function `f[T]` would need another word. *The same
for structs and impls*: a struct that holds a borrow has to be recognised as one, and an impl has to fit its struct.
*Only a better message*: it exists since the first round, and the mistake was made all the same.
**Consequences.** + 7 words less in the library, and none of the three mistakes. + The error is where the decision is. − `ref` has
one exception that has to be known when reading the rule, though not when writing code.

### TD-091: A closure borrows what a captured borrow leads to

**Status:** Accepted. Refines TD-035.
**Context.** With `total: &mut u32`, the closure `fn [&mut total] () { .. }` held a `&mut &mut u32`. Inside, `*total` was the
borrow and not the number, and since a parameter cannot be borrowed exclusively, it was refused altogether (MEM-10). One
agent of three wrote this, and there was no good way to say what it meant.
**Decision.** If a variable that is captured with `&x` or `&mut x` is itself a borrow, the closure borrows what it leads to, as
a call does that gets the variable as an argument (SYN-37, MEM-15, MEM-25).
**Alternatives.** *A capture `&mut *x`*: one more form for the same. *Moving the borrow into the closure*: it cannot be used
afterwards, so not in a loop.
**Consequences.** + `&mut x` in a capture list means the same as in a call. − A closure cannot hold a borrow of a borrow. No
program needed one.

### TD-092: Two rules less to know

**Status:** Accepted.
**Decision.** `Box`, `String` and `Vec` belong to the prelude, except in the library `core` (MOD-9). A handler with a block may
end if the call has no result (ERR-6): `remove(path) catch _ { };`.
**Reasons.** Two of three agents forgot to import `Box` for a `SpanMut[Box[dyn Account]]`. The three names are in nearly every
program that gets memory, cost a line of tokens each, and mean nothing else anywhere. The rule for handlers exists
because an expression without a value has no meaning, and `()` is a value that is always there.
**Alternatives.** *A certain fix for the import*: exists, and still costs a turn. *`let _ = f() catch ..`*: the call would still have
to end somehow.
**Consequences.** + 37 lines less in examples, benchmarks and the specification. − A program without an allocator can name `Vec`; it is refused by
its effects or when it is linked, as before.

### TD-093: A byte literal is an integer literal of type `u8`

**Status:** Accepted.
**Context.** Three of three agents compared bytes with bare numbers such as `48` and `40`, and so did I, in the library with
`0x30` and in the kernel `tokens`.
**Decision.** `b'x'` is a token of its own in the grammar, and in the tree another spelling of an integer literal
(LEX-16, TYP-12). It has always the type `u8`. A literal in the quotes of another type, such as `b == '('` or
`text.split(",")`, gets a certain fix.
**Alternatives.** *A kind of node of its own*: nothing would treat it in another way. *`'x'` as a number where a `u8` is needed*:
then the type of a literal would depend on its place, and `'é'` would be an error of its own.
**Consequences.** + No code changes behind the parser, and OP-Bin stays as it is. − A number has one more spelling.

### TD-094: In a pattern, a name in upper case is a constant

**Status:** Accepted. Refines TD-040.
**Context.** A bare name in a pattern was always a new variable, so a constant of the same module could only be matched as
`module.LIMIT`. I wrote `LIMIT => ..` myself while testing TD-093, as everybody does who knows Rust. It was refused twice, since
no variable may be written in upper case (SYN-46), and none of the messages said what to write.
**Decision.** Since such a name cannot be a variable, it names the constant (SYN-40).
**Alternatives.** *Look the name up, as Rust does*: then a new constant could turn a variable into a comparison. Here the
spelling decides, without looking anything up.
**Consequences.** + The usual spelling is right. − None that is known: these programs were refused before.

### TD-095: A target is one row in a table, and the other crates ask it

**Status:** Accepted.
**Decision.** The crate `opoka-target` has a row for each machine: the kind of processor, the system, whether the code belongs to
a kernel, and the name that LLVM and Cranelift use. It answers questions such as `hosted()`, `aligns()` and `has_code()`. The
machine is part of a build, of a module of LIR, and of the keys of the cache. A text of LIR that names its machine is for
that one only.
**Alternatives.** *Triples as in LLVM*: they name vendors and libraries that mean nothing here, and a wrong one is
accepted silently. *A file for each target, as Rust allows*: no user has asked for a machine that is not in the list, and each
one needs code in the compiler anyway.
**Consequences.** + In a trial with RISC-V, five places outside of the crates for targets and assembly had to know it, besides
arithmetic that Cranelift lacks there (TD-106). − A new machine needs a new compiler.

### TD-096: Without a system, `opc` adds a start and a linker script, and a program can bring its own

**Status:** Accepted.
**Context.** The first instructions of a program set the stack before any function can run, so no usual function can be the first.
Rust and C leave this and the linker script to the user, who mostly copies them from another project.
**Decision.** The start is a `@naked` function made by the compiler: stack, floats, zeros, then `@entry`. The script puts the
stack between the start and everything else. `--at`, `--stack` and `--script` change that, and a program that exports `_start` has
its own start.
**Alternatives.** *Nothing*: the honest minimum, and a barrier for programs written by models, which would copy scripts from
C projects with other names in them. *A start for each board*: endless, and not the task of a language.
**Consequences.** + `hello.op` runs on two machines with no other file than one for the serial port. − A PC needs 40 instructions
of its own before the start, because emulators and loaders start it in its mode for 32 bits.

### TD-097: What a C compiler's library does is written in Opoka and linked as weak symbols

**Status:** Accepted.
**Context.** Machine code calls functions that processors have no instruction for: `memcpy`, the division of 128-bit numbers, `fmod`,
roundings. With a system, they come from the C library and from libgcc. For a bare machine, the latter is part of a C compiler for it,
and is made with that compiler's settings about floats and about accesses that are not aligned.
**Decision.** `core.support` has them, in 420 lines of Opoka. After making object files, `opc` reads which names are missing and
translates only those. They are weak, so a program or a kernel that has its own keeps it.
**Alternatives.** *Rust's `compiler_builtins`*: another compiler in every build. *libgcc*: see above.
**Consequences.** + The language does not need any other one at run time. + The same functions are tested against those of C on
Linux. − LIR got a third kind of visible name, `weak`.

### TD-098: Assembly names functions and statics with `in(sym)`, and `@naked` functions are assembly alone

**Status:** Accepted. Refines TD-028.
**Decision.** An operand `in(sym) NAME` puts the name that the linker knows in the text. It is the only way to use a handler of
interrupts. A `@naked` function consists of one `asm` with such operands that does not return (ATT-13).
**Reasons.** Names of functions are made by the compiler and can change. Boot code, tables of handlers and changes between threads
cannot be written with a compiler's own instructions around them.
**Alternatives.** *Files with assembly only*: they are possible too (`.s` on the command line), but then the compiler knows
nothing about what they call. *Global `asm`, as in Rust*: a second way for the same.
**Consequences.** + The board of the tests is one file in one language. − Cranelift takes no assembly, so it goes to an object file
of its own, and names that both files use get a mark that keeps two libraries apart.

### TD-099: One text of `asm` for each line

**Status:** Accepted. Changes SYN-25.
**Context.** A block with ten instructions was one text with `\n` in it. The first programs for this phase had 40 lines in one string.
**Decision.** `asm("first", "second", in(reg) x)`: texts first, one for each line, then operands.
**Reasons.** It is how Rust writes it, so models know it, and a diff shows the line that has changed. The language has no
strings over several lines, and assembly alone is no reason to add them.
**Consequences.** + No escapes. − None that is known.

### TD-100: Only the processor calls a handler of interrupts

**Status:** Accepted.
**Decision.** A function marked `@interrupt` ends with an instruction that only makes sense after an interrupt, so calling it or
using it as a value is an error (ATT-7). The compiler puts code around it that saves all registers which the program can change,
with the features of the whole build. The handler itself is a usual function.
**Alternatives.** *A calling convention, as in LLVM*: Cranelift has none, and LLVM none for 64-bit ARM. *Unsafe to call*: there is no
way in which a call would be right.
**Consequences.** + Both backends and both processors do the same. − It saves more than a short handler needs: 700 bytes on ARM. A kernel
target saves no vectors, and `@naked` can do less.

### TD-101: On ARM without a system, every access is aligned

**Status:** Accepted.
**Context.** Until a program has made tables of pages, ARM processors treat memory as devices, and an access whose address is no
multiple of its size is an exception. Code for Linux has such accesses, and so has libgcc.
**Decision.** `aarch64-none` and `aarch64-kernel` split them. LLVM has a switch for that, and for Cranelift the backend does it itself.
**Alternatives.** *Only until the tables are there*: the compiler does not know when that is. *Leave it to the user*: the exception comes
before there is anything that could report it.
**Consequences.** + The 112 tests pass with the check of the processor switched on. − Reading values that are not aligned costs up to eight
instructions instead of one.

### TD-102: Kernels are targets of their own

**Status:** Accepted.
**Context.** A kernel must not change the registers for floats of the programs that it runs. C compilers have switches for that
(`-mno-sse`), and forgetting one is an error that shows itself in another program.
**Decision.** `x86_64-kernel` and `aarch64-kernel` refuse floats and vectors in LIR, with the place in the program, and make code
without these registers.
**Alternatives.** *An option for `…-none`*: it would be part of every message about a target. *Allow floats in software*: slow code that
nobody has asked for, and a surprise.
**Evidence.** A module in Opoka works in Linux 6.8 (`docs/TARGETS.md`, §5). The tests look at every instruction.
**Consequences.** + The mistake is not possible. − A kernel that saves the registers itself around some work cannot say so yet.

### TD-103: Operations on literals are calculated at once and have no effects

**Status:** Accepted. Changes TYP-6 and EFF-5.
**Context.** Code for hardware is full of `1 << 5` and `64 * 1024`. Each of them had the effect `trap`, so functions declared an effect
for something that cannot happen.
**Decision.** The compiler calculates an operation whose operands are literals. If it would trap, it is an error. Otherwise it has no
effect. The same holds for a literal index into an array.
**Alternatives.** *The same for constants with names*: then the effects of a function would depend on the value of a constant in another
module.
**Consequences.** + Functions that only calculate with such numbers need no effect. + Mistakes such as `1_u8 << 9` are found while
compiling. − Two rules have an exception.

### TD-104: A function for some processors is unsafe to call elsewhere, and `has_feature` takes a literal

**Status:** Accepted.
**Decision.** `@target_feature("avx2")` changes what a function is compiled for, and nothing about its type. Calling it from a function
without the feature needs an `unsafe` block with the reason (UNS-7). `core.arch.has_feature("avx2")` asks the processor. The name is a
literal that the compiler checks, so a misspelt name is an error and not `false`. The interpreter answers `false`, and constants cannot
ask.
**Alternatives.** *Several versions chosen by the compiler*, as GCC's `target_clones`: hides a jump in every call. *Features as part of
the type*: every generic function would have to know about them.
**Consequences.** + It is Rust's model, which models know. − The compiler does not see that the `if` in front of the call is the reason.

### TD-105: `--cpu` asks Clang what a processor has

**Status:** Accepted.
**Context.** `--cpu native` went to LLVM alone. Programs did not see what their processor has, and Cranelift refused the option.
**Decision.** Clang defines a macro for each feature, and says how it calls itself for a processor. `opc` reads both once, so `@cfg`,
Cranelift and LLVM know the same.
**Alternatives.** *A table of processors*: LLVM has one, and it grows with every version.
**Consequences.** + One source. − `--cpu` needs Clang also with Cranelift. `--features` does not.

### TD-106: RISC-V and WebAssembly are tried, and not added

**Status:** Accepted.
**Context.** The directive asks for x86-64 and ARM first, and for an investigation of RISC-V and WebAssembly.
**Decision.** Both were made to pass the tests, in patches of 277 and 519 lines (`docs/trials/`). They are not part of the compiler.
**Reasons.** The trials answer what the investigation asks: what is missing, and what a third machine costs. A target that nobody uses has
to be kept right in every later phase, and the tests take longer with each one.
**Consequences.** + It is known that 64-bit RISC-V is near and that 32-bit addresses are far. − The patches get old. They say for which commit
they are.

### TD-107: The compiler applies C's rules for values itself

**Status:** Accepted. Implements FFI-2.
**Context.** C passes a struct in registers, on the stack or by its address, depending on the processor, on its parts and on how many
registers are left. No backend does that: Clang decides it before it makes LLVM IR, and Cranelift knows only numbers and two kinds of
pointers.
**Decision.** `opoka-lower` applies the rules of System V on x86-64 and those of the AAPCS64 on ARM when it makes LIR. What is left for a
backend are numbers and two facts about pointers: `copied`, for a value that lies among the arguments on the stack, and `result`, for the
place of a result. Where the rules leave registers or places on the stack empty, arguments without a meaning fill them.
**Reasons.** Both backends get signatures in which everything is decided, so there is one set of rules for each processor to test. Filling
is the only way to say "the rest is on the stack" that both understand.
**Alternatives.** Wrappers in C need a C compiler and one more file for each program. Rules in every backend would have to agree.
**Evidence.** `tests/tools/abi.py` makes random types and signatures and compares them with GCC and with Clang, in both directions.
**Consequences.** + Structs, unions, enums, packed structs and numbers of 128 bits travel by value. − GCC and Clang 18 differ in one case:
Clang leaves a register empty behind a number of 128 bits that did not fit. Opoka does what the ABI says, and GCC. − On x86-64, values that
are aligned to more than 16 bytes are refused as parameters: they need a stack that is aligned better, which Cranelift does not make.

### TD-108: A union can be `Copy`

**Status:** Accepted. Changes TYP-39.
**Context.** Every field of a union is `Copy` (TYP-17), but the union itself was not, so a struct from C with a union in it could be used once.
**Decision.** A union can derive `Copy`, and `Clone` together with it. Nothing else: nothing says which field has a value.
**Consequences.** + Data from C can be copied like any other.

### TD-109: Variadic functions can be called, and not defined

**Status:** Accepted. Implements FFI-7.
**Context.** `printf`, `open`, `fcntl` and `ioctl` are variadic. A declaration without the `...` happens to work on some processors for some
arguments, which is worse than an error.
**Decision.** Only a declaration in an `extern "c"` block has `...`. No type of functions says it, so such a function is no value. Each call
has a signature of its own in LIR. C's silent conversions are errors with a certain fix. For Cranelift, which cannot set the register
`al` that x86-64 wants, calls go through a few instructions of machine code that do it.
**Alternatives.** Wrappers in C, as before. Defining variadic functions needs `va_list` in the language, for something that Opoka does better
with a `Span`.
**Consequences.** + The system interfaces are there. − A variadic callback, which few libraries take, still needs C.

### TD-110: Strings for C have a literal and two types

**Status:** Accepted. Implements LEX-22 and FFI-9.
**Context.** C finds the end of a string by its zero, and a `str` has none. A missing zero is not found by any test that is lucky.
**Decision.** `c"text"` is a `static CStr`, whose zero the compiler adds. `CStr` is a view and `CString` an owner. A `str` literal where a
`Ptr[u8]` is expected is an error whose certain fix is the C string.
**Alternatives.** A zero behind every `str` literal would make the mistake work for literals and fail for other texts. `b"text\0"` has to be
remembered.
**Consequences.** + One letter instead of a rule to remember. − One more kind of literal.

### TD-111: Declarations come from headers, and Clang reads them

**Status:** Accepted. `opc bind`, `opoka-bind`.
**Context.** A declaration of a C function that is written by hand is wrong sooner or later, and nothing notices. SQLite has 291 functions.
Headers are full of macros, conditions and extensions of compilers, so whoever reads them has to be a C compiler.
**Decision.** `opc bind HEADER` asks Clang three times: for its syntax tree in JSON, for the layout of each struct, and for the macros, whose
values Clang calculates as constants of an enum that is added to the header. What comes out is an ordinary module of Opoka: text that one
can read, check and keep. Names follow the conventions of Opoka, with `@link_name` for the symbol. Bit-fields become structs with a bit
layout, and parts without a name become fields. What a macro stands for is a question to Clang too: a value with its type, a type, or
another name of a function or a variable. Whatever has no counterpart is left out, with the reason. The functions have all effects but
`suspend`, unless `--effects` says better, because no header says what a function does.
**Reasons.** Sizes and offsets are Clang's, not calculated again. A module as text needs nothing new in the language, and C compilers are not
needed by whoever builds the program later.
**Alternatives.** libclang would be a dependency in C++ with an interface that changes. A parser of our own would be a second project. Importing
headers while compiling, as Zig and Swift do, makes every build depend on a C compiler and on the headers of the machine.
**Evidence.** `tests/tools/headers.py` makes random headers, and compares every field, size, constant and passed value with GCC and Clang. It
found that Clang's option to print the layouts of all types changes what Clang calculates: attributes behind a struct were ignored. The
binder makes Clang need each layout instead. Before the binder writes a module, this compiler checks it, and compares each size, alignment and
offset with Clang's. 171 headers of the system (20,252 functions and 4,090 types) pass, and programs with seven libraries do what they should.
**Consequences.** + zlib, SQLite and the system's own headers can be used at once. + Functions that only a header has (`static inline`) can be
called too: `--inline FILE.c` writes a function in C for each of them. − Macros with parameters are left out, and so is what takes a `va_list`.

### TD-112: Data for C can be part of the program

**Status:** Accepted. Changes CMP-6.
**Context.** C libraries take tables: options, commands, methods. They hold pointers to strings and functions. A constant or static could hold
no raw pointer at all, so such a table had to be made when the program ran.
**Decision.** A raw pointer in a constant or static is null, a number that the program gives, or leads into a static or a literal. The linker
writes the address. Asking for such an address as a number while compiling is an error, because nobody knows it yet. The interpreter marks its
own addresses, so that every number of the program can be told from them.
**Consequences.** + `static COMMANDS: [Command; 3] = [Command(name: c"double".ptr(), run: Option.some(double)), ..]` needs no code at the start.

### TD-113: Functions at addresses are values of C function types

**Status:** Accepted. FFI-10.
**Context.** `dlsym` gives a `void *` that is a function. C has special values such as `((destructor)-1)`.
**Decision.** `core.c.function_at(p)` gives `Option` of the function type that is expected, and `none` for null. It is safe, because calls through
values of these types are unsafe anyway (FFI-4). The compiler implements the trait `core.c.Function` for exactly these types.
**Alternatives.** A general `transmute` is a large unsafe tool for a small need.
**Consequences.** + A missing symbol is a `none` that cannot be overlooked.

### TD-114: The command line names the libraries

**Status:** Accepted. FFI-6.
**Decision.** `-l NAME` and `-L DIR` mean what they mean for a C compiler, and shared libraries can be given by their paths. `opc run` finds them
again when it starts the program. If symbols are missing, the message says which, and how a library is linked, before it shows what the linker
wrote.
**Alternatives.** An attribute in the source (`@link("z")`) is comfortable, but where a library is and how it is linked belongs to the machine
and not to the module.
**Consequences.** + No habit has to change. The manifest of a package will name libraries in the same way (Phase 10).

### TD-115: Fields without an address are looked at as copies

**Status:** Accepted. MEM-35, MEM-36.
**Context.** Fields of packed structs and bit layouts cannot be borrowed. `==`, `f"{x.field}"` and `x.field.method()` borrow, so they were errors.
Patterns through a borrow borrowed such fields without a word, and derived implementations did that too.
**Decision.** Where only the value counts, a copy of a `Copy` field takes its place. A pattern that would borrow such a field is an error.
Derived implementations read the fields by their names.
**Consequences.** + `entry.kind == Kind.ready` works for a struct with a bit layout. A misaligned borrow cannot come from a pattern any more.

### TD-116: Headers come from what is exported

**Status:** Accepted. `opc header`.
**Context.** Whoever writes a library in Opoka for programs in C needs a header for it, and one that is written by hand goes wrong like a
declaration that is written by hand.
**Decision.** `opc header FILE...` prints a header for C and C++ with the functions and statics that the files export, and the types that these
need. A type without a layout for C becomes a name without contents, so that C can only hold pointers to it. Doc comments go along, and the
condition of an `unsafe fn` is a line `Safety:`. For each struct there is a `static_assert` about its size.
**Reasons.** The compiler knows the layouts already. The assertions make the other compiler check them, in every program that uses the
header.
**Alternatives.** Attributes that say how something looks in C, as cbindgen has, can come when somebody needs them.
**Evidence.** `tests/tools/headers.py` goes the whole way round with random types: header, module in Opoka, header again, program in C.
**Consequences.** + `Box.into_raw` and `Box.from_raw` let C keep a value of Opoka. A program in C, C++ and Rust uses the same library in the
tests.

### TD-117: Literals are allowed in interpolations

**Status:** Accepted. Changes LEX-17.
**Context.** `f"{(name orelse "?")}"` was an error, because older languages end the string at the second quote. Python allows it since 3.12, and
this is what one writes without thinking.
**Decision.** An interpolation can contain literals of strings, characters and bytes. Other f-strings, braces and line breaks are still errors.
**Reasons.** The lexer knows where it is: an interpolation ends with its brace and not with a quote. Without other f-strings nothing is nested,
so that this stays easy to read, and a lexer needs no stack.
**Consequences.** + One mistake less to correct. − Tools that colour text by simple patterns can show such a line in a wrong way.

### TD-118: Other languages meet Opoka at the C ABI

**Status:** Accepted.
**Context.** The directive asks for cooperation with C++, Rust and assembly. C++ has no ABI that one can rely on for templates, exceptions and
inline functions, and Rust promises none for its own functions.
**Decision.** Nothing in the language knows C++ or Rust. Both sides use `extern "C"`, with `#[repr(C)]` types in Rust. A function of C++ that has a
symbol can be called by its mangled name in `@link_name`, if its types are those of C. No exception and no panic may leave a function that
Opoka calls (FFI-8).
**Reasons.** cxx, autocxx and Swift's importer show what more would cost: either a generator of wrappers in C++ for each library, or a complete
Clang in the compiler. The C ABI is what all systems languages agree on.
**Evidence.** `tests/ffi`: a class of C++, whose objects come from a wrapper and whose methods are called directly, and an exception that a
wrapper turns into a message; a library in Rust with a struct, a callback and an owned value; a library in Opoka for a program in Rust; a
module for Python. Clang optimises LLVM IR from `opc emit --llvm --object` together with C (`-flto`), and no call between them is left.
**Consequences.** + One mechanism for all languages. − A library that has only templates needs a file in C++ that uses them.

---

## Decisions of the maintainer

These are not engineering decisions, and only the maintainer changes them.

1. **Licence.** `MIT OR Apache-2.0`, dual-licensed as in the Rust ecosystem. The texts are `LICENSE-MIT` and `LICENSE-APACHE`.
2. **Governance.** One maintainer, no external pull requests for now ([CONTRIBUTING.md](../CONTRIBUTING.md)).
3. **Budget and API access for E2.** None so far. E2 and E3 need live runs with several model providers. What was done instead
   is tagged as *not E2 evidence*.
4. **Name.** Opoka, since 2026-12-30 (TD-191).

### TD-119: Jumps as arms and prefix operators in interpolations are short forms

**Status:** Accepted. Changes SYN-19, SYN-38 and CAN-8.
**Context.** In the third check by hand, two of three agents wrote `x => return y,` and all three wrote `f"{*v}"`, although the guide showed
the right forms. `x orelse return y` was right already, so the arm was the exception.
**Decision.** Both are accepted. The tree has a block with one statement for such an arm, and canonical form writes it as one.
**Reasons.** There is still one form in the tree and one in canonical text. A mistake that everybody makes in the same way has only one meaning.
**Consequences.** + Fewer rounds of repair. − A formatter now adds braces, and not only layout.

### TD-120: A box lends what it holds, and a `str` is an f-string

**Status:** Accepted. Changes TYP-3.
**Context.** `eval(left)` with a `&Box[Expr]` for a `&Expr`, and `io.println("done")`, were errors with one obvious meaning.
**Decision.** Two more coercions. `&Box[T]` becomes `&T`, as `&**b` does; `&mut` in the same way. A `str` may stand where the parts of an f-string
are expected. A literal with a brace may not: `"{name}"` is a forgotten `f`.
**Reasons.** Neither copies, converts or costs anything. A text that is printed is never read as a format, so nothing can be injected.
**Alternatives.** The same for `&String` and `&Vec[T]`: all agents write `as_str()` and `span()` without trouble, so there is no need.

### TD-121: The library uses the names that agents know

**Status:** Accepted.
**Context.** In three checks by hand, agents that had read the guide still wrote what they knew from Rust. Where the name existed, the
program was right the first time.
**Decision.** What Rust's library has with the same meaning has the same name here. What means something else gets another name, and the
compiler has a hint for the habit.
**Alternatives.** Shorter names of our own (`Map`, `Set`). They save a token each and cost a round of repair.
**Consequences.** + The guide only has to say what is different. − The names are those of 2015 and not always the best.

### TD-122: The library gives the same results on every machine

**Status:** Accepted.
**Context.** `sin` of two C libraries differs in the last digit, `HashMap` of Rust and Go changes its order from run to run, and dates depend on
the machine's settings. A test that passes for one agent then fails for the next.
**Decision.** Functions of mathematics are calculated by the library's own code. Every iteration has an order that is part of its definition. No
function reads the locale, the time zone or an environment variable, unless that is its purpose.
**Consequences.** + Outputs can be compared, cached and used as tests. − Tables and algorithms that a C library would have are ours to
write and to test.

### TD-123: `HashMap` keeps the order of insertion

**Status:** Accepted.
**Context.** The order of a hash table either depends on the hash, so that the hash is fixed for ever and an attacker can prepare collisions,
or it changes from run to run.
**Decision.** Keys and values are in one array in the order in which they came. The table holds positions in it. Removing leaves a hole, so that
the others keep their order, and the holes are closed when there are too many (changed on 2026-12-25; the first plan moved the last entry into the
gap). Each map mixes the address of its first table into its hashes, so programs that count on collisions of one map miss the others.
**Reasons.** Python has done this since 3.7, and `indexmap` in Rust. Iteration is as fast as over an array, and the hash can have a random key
in `std` without changing any output.
**Alternatives.** Open addressing with the entries in the table, which is faster by a memory access for each successful search.

### TD-124: A dependence has a part for each place in a type where a borrow can be

**Status:** Accepted. Changes MEM-16 to MEM-19, MEM-22 to MEM-24, TYP-30 and TYP-41.
**Context.** A `Vec` could not hold borrows. Agents asked for `Vec[str]` in every check by hand. Until now a value had one dependence for all that
it holds, so a text copied out of a list would have kept the list borrowed: `for w in words.span() { best = *w; }` could never return `best`.
Reading the checker for this showed worse. It followed one exclusive borrow and not two in a row, and eight kinds of programs that read memory after
its end were accepted: stores through a struct that holds `&mut`, through such a struct that came in by value, through a borrow of one, through
`&mut &mut`, by a function value, and from one borrow of a struct to another; results that a trait object hides; methods of an `impl` for types that
borrow nothing, used for others. A linear value could also get lost in an ordinary struct.
**Decision.**
- The dependence of a value has a part for each *spot* of its type: for each `&`, view and callable, for each `ref` type, and for each type
  parameter where the type is not known. That is what Rust's lifetimes are, except that nobody writes them and a `ref struct` has one for all
  its own fields.
- A clause such as `in self` stays as it is. The types say what reaches which spot: a `T` in the result can only come from a `T` in what is named,
  because a function knows nothing about `T`, unless a bound makes one of something else.
- A body is held against the same calculation that callers use, with its own parameters as the arguments. A method of an implementation is held
  against the trait's signature too.
- A store through a borrow changes every place from which the borrow can have been made. A callee cannot store a borrow of a place in that place.
- `Vec`, `Box` and later collections take `ref T`. What changes while it is shared (`Cell`, `Mutex`, channels) does not.
- `Box[dyn Tr]` holds only what borrows nothing, because its type cannot show it.
- An exclusive borrow that is passed on is lent after the other arguments, as a receiver is: `put(v, v[0])`.
**Alternatives.** Named lifetimes as in Rust: exact, and the part of Rust that agents and people get wrong most. One dependence for each depth of
borrowing, which is simpler and wrong for generic functions: two types that are unknown here can have different depths where they are known.
**Evidence.** `tests/tools/borrows.py` writes the same random functions in both languages and compares the verdicts with those of `rustc`. It now
also makes lists of borrows, lists of lists, and with `--nested` borrows of borrows in structs, behind traits, in generic functions and in closures,
and structs that borrow from themselves. Measured again after threads and tasks: of 60,000 functions with lists, both accept 18,903 and refuse
40,853. Rust alone refuses 242, each of which it accepts in the second form that the tool writes for known differences, and Opoka alone one. Of
90,000 nested ones, both accept 18,453 and refuse 71,143. Rust alone refuses 255: all but one in known forms, and that one, a borrow of a part
that owns its value inside something that holds another borrow, was looked at by hand and is right. Opoka alone refuses 149: all of a sample of
them read a borrow through a struct that holds a `&mut`, and are the price of the last but one consequence below. The holes, and what the random programs found on the way, are cases in
`compiler/crates/opoka-query/tests/ownership.txt`.
**Consequences.** + Lists of texts and borrows are as exact as in Rust, without lifetimes in signatures. + The holes are closed. − A `ref struct` with
several borrows cannot tell them apart. − A generic function that gives two of its arguments to a function value has to say that one may end up in
the other: `t: T in u`.

### TD-125: A scope of threads is a linear value

**Status:** Accepted. Changes CON-6 and CON-7.
**Context.** Threads that borrow need something that waits for them before the borrowed values end. Rust had a guard whose destructor waited, and
found in 2015 that safe code can lose a guard (`mem::forget`, a cycle of `Rc`). Since then it has `thread::scope(|s| ..)`: a function that calls a
closure and waits afterwards. The first draft of chapter 08 had the same.
**Decision.** `Scope.new()` gives a `ref linear` value, and `s.wait()` is the only way to consume it. What the threads borrow is part of its type's
dependence (`&mut self in f`), so all borrows last until `wait`. `spawn` starts a thread, and `spawn_with_result` gives a handle as well.
`thread.spawn(f)`, for threads without a scope, takes `static F`. `wait` and `join` have the effect `block`, and `spawn` does not, whatever the thread
does.
**Reasons.** Opoka has linear types, and the checker already refuses every way to lose one. Without the closure around it, captures are not written
twice and are not borrows of borrows, `try` and `return` work, and a scope can be passed to a function that adds threads to it. The message when
`wait` is missing says what to write.
**Alternatives.** The closure: safe without linear types, and what agents know from Rust. In the first drafts of our own tests it was the main source
of errors. A destructor that waits: hides waiting (EFF-12), and is unsound if a value can be lost.
**Evidence.** `tests/hosted/threads.op`, `locks.op` and `channels.op`, in the interpreter in many orders, and natively on both processors. Trying the
library found three holes in the compiler, now closed: closures counted as `Send` whatever they captured, `Span[T]` asked for `Send` instead of `Sync`,
and the captures of a closure that a call uses up ended only with the caller, after the scope had been told that the thread was done.
**Consequences.** + One way for threads and tasks. − A program ported from Rust has to be rewritten here; the hints say how. − Every way out needs
`wait`, for which `defer` is one line.

### TD-126: A function that can pause becomes a state machine in a frame of known size

**Status:** Accepted. Adds CON-25; changes CON-10 to CON-14 and EFF-8. Completes TD-013.
**Context.** Tasks can keep what they need on a stack of their own (Go, Erlang), in objects that the runtime allocates for each call (C#,
JavaScript, C++), or in one object of known size (Rust, Zig). The first two need a runtime, which Opoka does not have (P16).
**Decision.**
- The middle representation of a function with `suspend` is rewritten: it takes a pointer to a frame, begins with a jump to where it stopped, and
  every variable that is needed after a pause lives in the frame. The analysis that decides this looks at what may hold a value, what is used
  later, and what has its address taken.
- The frame has room for the largest frame of the functions that are awaited. So one block of memory holds a whole task, and `await` is a call
  that may return "paused". The interpreter and both backends run the same rewritten form.
- The size is known, so the callee has to be: no `suspend` behind function pointers, borrowed closures and trait objects, and no function
  that awaits itself.
- `core.task` gives `layout`, `begin`, `resume` and a `Waker`, which is a pointer and a table of three functions. A waiting function asks for the
  waker of whichever executor runs it. What needs a certain executor, such as the timers of `std.task`, asks whether the table is its own, and
  traps otherwise.
- `std.task` has one executor: `task.run(f)`, for the thread that calls it. Tasks start in a `task.Scope`, which is the scope of TD-125. A task is
  one block of memory. A list without locks takes the tasks that any thread wakes, and the executor sleeps at an address when nothing is
  to be done.
**Reasons.** Ordinary code: `await` marks every pause, borrows over a pause are checked like any others, because a frame does not move
once it has begun, and no `Pin` is needed. One thread is the right first executor: tasks need no locks and no `Send`, and the same input
gives the same order.
**Alternatives.** An executor with several threads that share tasks. It needs a check that everything a task keeps over a pause is `Send`, which has
to look into the body of each function; it can come later without changing programs. Cancellation by dropping a task, as in Rust: every `await`
could then be the last thing a function does, which is a well-known source of errors there, and scopes could not lend.
**Evidence.** `tests/run/tasks.op` and `tests/hosted/tasks.op`. `tests/tools/behaviour.py --pauses` lets random functions with borrows and destructors
pause in many places and compares what they do with the same functions in Rust: 3,228 functions, in the interpreter and as machine code of both
backends for both processors, without a difference.
**Consequences.** + No allocation for a call, and none in a freestanding program unless it wants tasks on the heap. + A program can write its own executor in a
page. − A recursive function needs a task for each level. − No trait objects with `suspend`. − A task that calculates for long holds up the
others; `task.blocking` moves it to a thread.

### TD-127: The interpreter runs threads in many orders and finds races

**Status:** Accepted. Adds PRO-22.
**Context.** An error between threads shows itself once in a thousand runs, on another machine. An agent that gets "all tests pass" believes it.
**Decision.** The interpreter has threads of its own. Before every operation that others can notice, another thread may go on, and a number decides
whether and which. Relaxed loads may find older values, as the memory model allows. Clocks in the memory know which accesses nothing orders, and
report a data race even when the accesses were far apart. A program whose threads all wait is reported as stuck, with what each of them is
doing. `opc test` repeats every test that starts threads in 64 orders, and names the first that goes wrong; `--order N` repeats it.
**Reasons.** The orders come in eight kinds, because no kind finds everything: with many changes and with few, with new threads that begin at once
or together, and with ranks, so that one thread finishes before the others go on. `tests/races` has a program for each typical mistake; the
rarest, a count that is read and written in two steps, is found in one of the 64 orders with a probability above 99 %.
**Alternatives.** Trying all orders, as `loom` does: complete for tiny programs, and hopeless for those that agents write. ThreadSanitizer: only sees
the order that happens, and no weak memory.
**Evidence.** Each ordering of the library was weakened in turn, in 47 variants. The tests notice 38. Six of the others are stronger than they have to be,
in channels and conditions, and three order operations on different addresses, which this interpreter always runs in one order (PRO-22).
**Consequences.** + A wrong ordering is a test that fails with a number to repeat it. − A test with threads takes 64 times as long in the interpreter. −
What compilers and processors may do beyond the memory model's view of one run is not shown.

### TD-128: No lock may be held where a task can pause

**Status:** Accepted. Adds CON-26 and ATT-14.
**Context.** With one thread for many tasks, a task that waits for a lock stops the thread, and with it the task that has the lock and is only
paused. The program hangs, but only when both meet. In Rust this is a lint for some types (`await_holding_lock`), and a well-known trap.
**Decision.** A type can be marked `@must_not_suspend("reason")`. The ownership checker, which knows at each place what holds a value, refuses an
`await` while such a value is there, also inside of other values and in temporaries that last until the end of the statement.
**Alternatives.** A lint: agents overlook them. A lock for tasks that may be held over a pause: can still come, as another type.
**Consequences.** + The program does not compile, and the message says what to end and why. − A type parameter is not looked at, so a generic function that
keeps a `T` over a pause can still keep a guard.

### TD-129: A list and a text can do what a view of them can

**Status:** Accepted. Changes TYP-48 and TYP-51.
**Context.** `Vec` and arrays have few methods of their own; searching, sorting and iterating belong to `Span` and `SpanMut`. All agents in all checks by
hand wrote `v.iter()`, `v.sort()` and `s.trim()` on what owns the values, as in Rust. The compiler knew what was meant and had a certain fix, which
was a sign that the rule served nobody.
**Decision.** If a `Vec`, an array, a `SpanMut` or a `String` has no such method, the method of its view is meant. A `for` loop takes `&v` and `&mut v`. An
argument is still viewed only where it is written: `f(v.span())`.
**Alternatives.** `Deref` from `Vec` to `Span`, as in Rust: `Deref` gives a borrow, and a `Span` is a value here. Copies of all methods in `Vec`: two places for each.
**Consequences.** + What agents write first is right. − One more step in the search for a method, and a view that is not visible in the text.

### TD-130: Bounds for associated types stand in the parameter list

**Status:** Accepted. Adds TYP-53.
**Context.** Without them, no function could take "an iterator over `u32`", and `max` could not ask that the elements can be compared.
**Decision.** `[ref I: Iterator, I.Item: Ord]` and `[ref I: Iterator, I.Item = u32]`: one more kind of entry in the list where all bounds stand (SYN-9).
**Alternatives.** Rust has `Iterator<Item = u32>` and `where I::Item: Ord`, two forms for one thing. A trait with the element as a parameter (`Source[T]`) needs no new
form, but then each trait with an associated type needs a twin.
**Consequences.** + One form. An equality also teaches the compiler what a parameter is. − The borrow rules have to follow equalities: what an iterator gives
comes from the iterator, also if it has another name.

### TD-131: The name of a type in an effect list means what it does

**Status:** Accepted. Adds EFF-21.
**Context.** `Iterator.next` could only trap, so `map` with a closure that makes a `String` was an error. If `next` may allocate, then every function with a loop over an
iterator has to say that it does.
**Decision.** A trait's method can say `effects [trap, Self]`, and each implementation says what it does. In a generic function, `I` in the list stands for the effects of
the iterator, and `F` for those of the function `F`. Where the types are known, so are the effects.
**Alternatives.** An effect as a parameter of the trait, `Iterator[E]`: every bound would have to name it. Effects that are found out by looking into generic functions: the
signature would no longer say everything (P8).
**Consequences.** + `v.iter().map(f).collect()` has just the effects of `f` and `alloc`. + Many functions need no parameter `effect E` any more. − A generic function over
iterators has `I` in its list, and a trait with such a method cannot be used as `dyn`.

### TD-132: Operators for generic numbers, and for nothing else

**Status:** Accepted. Adds TYP-54.
**Decision.** On values of a type parameter with the bound `Number`, `+`, `-`, `*`, `/` and `%` call its methods. A type that a program declares still has no operators.
**Reasons.** `a + b` stays a calculation with numbers that can overflow, wherever it stands (P5). But `sum`, `gcd` or a mean should be written once.
**Alternatives.** No operators at all in generic code (`a.plus(b)`), which no agent guesses. Operators for all types, as in Rust and C++.

### TD-133: Bounds can tell two implementations apart

**Status:** Accepted. Changes TYP-35.
**Context.** `extend` should take an iterator, but also a `Vec` or a view. An implementation for all iterators and one for `Vec` were an error, because nobody looked at the bound.
**Decision.** Two implementations are apart if a bound of one asks for a trait that the type of the other does not implement. Every implementation there can be stands in the
package of the trait or in that of the type, so the answer cannot change with what else is compiled. A borrow of a type belongs to its package.
**Consequences.** − A package that implements a trait for its type later can break an implementation in another package that relied on the opposite.

### TD-134: A map is asked with whatever stands for its key

**Status:** Accepted.
**Decision.** `get`, `remove` and `contains` take anything that implements `KeyOf[K]`: `&K`, a `K` that can be copied, and `str` or `&String` where the keys are texts.
**Reasons.** Rust asks for a borrow, `m.get(&3)`, and finds `str` keys through `Borrow`. Agents forget the `&` for numbers. Both forms work here.

### TD-135: Some results may be ignored

**Status:** Accepted. Adds ATT-15 and changes ERR-9.
**Context.** `m.insert(k, v);` returns the old value, and `v.pop();` the last one. By ERR-9 each needs a `let _ =`, which nobody writes and which protects from nothing.
**Decision.** `@discardable` on the function. The library has it on `insert`, `remove` and `pop` of its collections. The rule stays for everything else, and for failures it never changes.

### TD-136: Only the modules of the library that a program can reach are read

**Status:** Accepted.
**Context.** Reading the library took most of the time that a small program needs, and the library is going to grow to several times its size.
**Decision.** The modules of the prelude are always read, the others if their path stands in the text of the program or of a module that is read. If a path into the library leads
nowhere, all of them are read, so that a message can say where the thing is.
**Consequences.** + An empty program is checked in 40 ms instead of 70. − A method from a module that nobody names would not be found; so methods of the basic types stay in the
modules of the prelude.

### TD-137: Files close by themselves, and errors know the path

**Status:** Accepted. Changes EFF-12 and EFF-15.
**Context.** The specification said that files would be linear values that have to be closed by hand. Every `try` between opening and closing would then need a `defer`.
**Decision.** A `File` is closed when its value ends, like memory. Writing goes straight to the system, so a failure shows where it happens, and `file.close()` tells whether the
system could keep everything. `io.Error` has a `kind` and the `path`, and all of `std.io`, `std.fs` and `std.env` fail with it, so that `try` works across them. Reading and writing
files and standard streams has the effect `io` alone: the wait is for a device and never for another part of the program.
**Alternatives.** A buffer in `File`, which is faster for many small writes: then a failure shows long after its cause, or in a destructor that cannot say so. A `String` that is
written at once does the same job.

### TD-138: Ordered maps are B-trees, and their order may be another type

**Status:** Accepted.
**Decision.** `BTreeMap` and `BTreeSet` keep up to 11 entries in a node, as Rust's do, with `range`, `range_mut` and the operations on sets. The largest value of a
`BinaryHeap` comes first, and `Reverse(value: x)` turns the order around.
**Evidence.** 60,000 random steps against a sorted list, without a mistake of Valgrind's; as fast as Rust's.

### TD-139: A range can be of any type

**Status:** Accepted. Changes TYP-51.
**Decision.** `a..b` makes a `Range[T]` for any `T`. Only ranges of whole numbers can be looped over.
**Reasons.** `random.range(0.0..1.0)` and `map.range("a".."b")` are what agents write.

### TD-140: Functions of mathematics are the library's own

**Status:** Accepted.
**Context.** The C libraries of different systems round differently, so the same program would give different results.
**Decision.** `core.math` has published algorithms, in Opoka, with tables that a tool in the repository calculates. All targets give the same bits.
**Evidence.** 184,000 results against 200 digits: every error is below 0.82 units in the last place, most below 0.66.
**Consequences.** − Slower than glibc, which uses larger tables: `exp` 9 ns instead of 4, `ln` 20 instead of 4, `powf` 48 instead of 13.

### TD-141: Methods of basic types can live outside of the prelude

**Status:** Accepted. Refines TD-136.
**Decision.** `core.math` and `core.whole` are read when a text has one of their public names after a point. Packages are read when a `use` names them.
**Reasons.** `x.sin()` needs no `use`, and a program without it does not wait for the module.

### TD-142: A type describes itself to a format, and attributes only change names

**Status:** Accepted. Adds ATT-16.
**Decision.** `@derive(Encode, Decode)` from `alloc.codec`. A format such as `json` implements `Encoder` and `Decoder`. `@encoded` gives other names, defaults and fields to leave out.
A type with `camel_case` or the like spells the names of its variants *and* of the fields in them that way: in Rust's serde the second needs an attribute of its own, which is often forgotten.
**Evidence.** 120,000 documents against Python's `json`.

### TD-143: Closures can capture `self`

**Status:** Accepted. Changes SYN-37.
**Decision.** `fn [self] (..)`, `fn [&self] (..)` and `fn [&mut self] (..)`. Agents wrote it, and the way around it was a variable with another name.

### TD-144: f-strings hold any expression without braces

**Status:** Accepted. Changes SYN-38 and LEX-17.
**Context.** Operators needed parentheses, `{(a + b)}`, so that a `:` could only begin a format.
**Decision.** `{a + b}`, `{x > 0 ? "yes" : "no"}` and `{v orelse 0}` are right. A `:` after a complete expression begins the format.

### TD-145: Small rules that the library ran into

**Status:** Accepted. Each stood in the way of code that is safe and that others would write too.
- `bool` has an order, `false < true`, so types that have one can derive `Ord`.
- `a[i..j]` of an array is a view, as it is for a `Vec` (TYP-14).
- Methods that change what a `SpanMut` shows do not need a `var`, because the view itself stays the same (MEM-10).
- A static may own things: it is one value and is never destroyed. `static ALL: Mutex[Vec[u8]] = Mutex.new(Vec.new());`. A constant may not (CMP-6).
- If only one implementation of a trait fits, it says what the arguments of the trait are.
- `1e9` is still no literal, but `1.0e9` is a certain fix.

### TD-146: Secrets decide neither branches nor addresses

**Status:** Accepted.
**Decision.** `crypto` calculates with secrets, and never looks them up in tables: AES is made of logical operations on the bits of eight blocks. Comparing tags takes the same time for all.
**Consequences.** − AES-GCM reaches 23 MB/s. ChaCha20-Poly1305 has 210 MB/s and is what the documentation recommends. Instructions of the processors for AES would be a later step.
**Limits.** Nobody but its author has reviewed this code. The results agree with OpenSSL's; that the machine code keeps the promise about time has not been measured.

### TD-147: A failed `assert` shows what it compared, without anything from the program

**Status:** Accepted. Adds to ERR-12.
**Context.** Libraries for tests have `assert_eq` and matchers, because `assert(a == b)` only says that it failed.
**Decision.** The interpreter, which runs tests, knows the values and types on both sides, and shows them: `left: [1, 2]`, `right: [1]`. It also shows the calls that led to a trap.
`assert(a and b)` is compiled like two asserts, so the report shows the half that failed. Machine code says only what and where.
**Alternatives.** Functions such as `equal(a, b)`: a second way to write the same thing, which needs `Format` for each type.

### TD-148: Random tests make inputs smaller through their choices

**Status:** Accepted.
**Decision.** `std.test.for_all` remembers the choices that made an input, each a small number. If a property fails, it leaves choices out and lowers others as long as the property still fails, as Hypothesis does.
**Reasons.** No type has to know how to become smaller, and an input can never break the promises of the function that makes it.

### TD-149: The compiler shows what a module has

**Status:** Accepted.
**Context.** The guide is a few pages that an agent reads before it writes a program. It cannot hold a library of 80 modules.
**Decision.** `opc guide library` lists the modules, and `opc guide core.date` prints one with comments and signatures, and without bodies. The protocol's `guide` does the same.

### TD-151: `orelse` takes a block, as `catch` does

**Status:** Accepted. Changes SYN-32 and ERR-8.
**Context.** `x orelse { io.println("no input"); return; }` was refused with a hint. The author of this language wrote it four times all the same while writing the library
and the solutions for the fourth check by hand, because `catch e { .. }` is right.
**Decision.** Both take a block, with the same rule: it has to leave.

### TD-150: Left out of the library

**Status:** Accepted.
**Decision.** No `Report` for errors with causes: `fail String.format(f"reading {path}: {e}")` does it. LZ4, whole numbers of any size, a compact binary format and a file system in memory
wait until a program needs them. `Read` and `Write` already let tests put memory in the place of files and connections.

### TD-152: Fewer reserved words

**Status:** Accepted. Changes LEX-8, LEX-9 and SYN-39.
**Context.** Round 4 of the checks by hand: `label` and `never` as names of variables each made a whole program invalid. `requires`, `internal` and `linear` are
just as likely as names, for example of a list of dependencies.
**Decision.** A word whose construct can be told from the next token is a name everywhere else: `label`, `effects`, `fails`, `safety`, `requires`, `ensures`, `internal`, `linear`.
`never` is an ordinary type name, and `todo` is special only as a call. For the words that stay reserved, the message says so.
**Consequences.** − The lexer looks one word ahead for ten words. 53 keywords are left of 55.

### TD-153: More short forms with one canonical form

**Status:** Accepted. Extends TD-119, CAN-8, SYN-19, ERR-6 and SYN-26.
**Context.** All agents, and the author, write `x => n = y,`, leave out the last comma of a `match`, put one behind a block, write `catch e => { .. }` and `x as u64`.
Each has exactly one meaning.
**Decision.** All of them are accepted, and the printer writes the canonical form. `x as T` is `T.from(x)`, so it exists only where no value is lost: `as` never
changes a number silently, which is what is wrong with it in Rust and C.
**Consequences.** + Trees, hashes and edits do not know the short forms, so nothing behind the parser changed. − Text that is not canonical is a little more common before `opc fmt`.

### TD-154: The count of a shift can be of any integer type

**Status:** Accepted. Changes TYP-6.
**Context.** All three agents wrote `u64 << u32`, as Rust, C and Go allow.
**Decision.** A shift has the type of its left operand. It traps when the count is negative or not less than the width; that is decided with the count's own value, before
it is converted, so a count of 2^32 cannot become 0.
**Reasons.** The rule against mixed types is there because a conversion could lose something, and here nothing can be lost.

### TD-155: What can be formatted can stand where an f-string is expected

**Status:** Accepted. Extends rule 7 of TYP-3.
**Decision.** `io.println(x)` means `io.println(f"{x}")` for each `x` with `Format`. It was right for `str` only, and a fix added the rest every time.

### TD-156: A closure may leave its dependence clause out

**Status:** Accepted. Changes MEM-20 and MEM-25.
**Context.** `v.sort_by_key(fn (p: &Page) -> str { return p.name; })` was refused until it said `in p`.
**Decision.** Without a clause, the result of a closure may depend on every parameter whose type can borrow. Whoever calls the closure by its name goes by the same
rule, so this is only less exact, and never wrong. Functions keep the clause, because their signature is all that a caller sees.

### TD-157: Fixes that keep the meaning are certain

**Status:** Accepted.
**Context.** Of the 18 programs in Opoka of round 4, 12 did not compile after `opc fix`, mostly for one or two reasons that had an obvious repair.
**Decision.** These fixes are now certain (`auto`): another name for a variable that hides one (MOD-8); the list of captures, with `&` for what is used later, or
`&mut` for what changes (SYN-37); `@derive(..)` for a type of the same module, and for the types inside it, if a trait is missing that can be derived;
a bound for a type parameter; `.clone()` where a value would be moved out of a borrow; the names of fields where the parts of a pattern stand in their order.
**Reasons.** Each either gives a program with exactly the meaning that the text has in Rust, or one that still does not compile. A hidden cost, such as that of `clone`,
is visible in the text after the fix.
**Limits.** `K: Copy` with a `String`, or an effect that is missing in a clause that was written, stay with the author.

### TD-158: Effects are still written, also on private functions

**Status:** Accepted; looked at again after round 4.
**Context.** A missing `alloc` was the most frequent message for two of three agents.
**Decision.** No inference. A signature tells everything that a caller needs (P4), and the checks of one function do not depend on the bodies of others, which keeps
incremental checking fast. If a private function has no clause at all, the fix that adds one is certain.

### TD-159: The oldest version that is enough

**Status:** Accepted.
**Context.** Cargo and npm take the newest version that fits, and need a solver and a lock file to repeat a build. Go takes the oldest one that every requirement
allows ("minimal version selection").
**Decision.** As Go does. `1.2.0` accepts later versions with the same first number, or the same second one while the first is 0. The requirements are followed from the
root, and the highest of the versions that are asked for wins.
**Reasons.** + The answer is unique, needs no search, and does not change because somebody publishes something. That is also the safest default: a version that was taken
over by an attacker reaches nobody who has not asked for it. − Repairs arrive only with `opc update`.
**Consequences.** One version of a package in a build. If two are needed that do not fit, the error names both packages that ask for them.

### TD-160: Packages are read, never run

**Status:** Accepted.
**Decision.** No build scripts and no procedural macros. Sources are directories and Git repositories; tags are versions. The files are read as objects out of the
repository, without a checkout, so that filters, hooks and submodules never matter. The lock file has a BLAKE3 hash of all files of a package, which is checked before every
build. Fetched versions are kept once for each user, by that hash.
**Alternatives.** A registry (needs an operator, and nobody runs one); archives over HTTPS (another protocol to trust, with the same content).
**Limits.** The hash says that nothing has changed, and not who wrote it. Signatures wait until there is somebody to vouch for keys.

### TD-161: A package promises what it does

**Status:** Accepted. Extends TD-031.
**Context.** Attacks through dependencies mostly use what a small package never needed before: the network, files, a process.
**Decision.** A manifest says `unsafe = false` and may list `effects`. The compiler refuses code that does more (MOD-3, MOD-20). If a new version declares more than the
one in the lock file, `opc fetch` and `opc update` stop until `--accept NAME`. `opc audit` lists what no rule can check: unsafe blocks and foreign functions.
**Reasons.** The effect system knows this anyway. No other language that was looked at can say "this parser does no input or output" about a dependency and have it checked.

### TD-162: Measurements are samples, and changes need two reasons

**Status:** Accepted. Carries out part of TD-028.
**Decision.** `std.bench` only takes times. The statistics are in `opc bench`: the median with a range from its order statistics, which holds for every distribution, and
the rank test of Mann and Whitney between two runs. `faster` and `slower` need p < 0.001 and more than 3 % in both the median and the lower quartile.
**Reasons.** Times have a long tail to one side, so means and standard deviations mislead. The lower quartile was added after a run beside other work reported +7 %
for unchanged code: disturbances only make samples slower.

### TD-163: Lints are apart from rules, and speak only when they can show it

**Status:** Accepted.
**Decision.** `opc check` has errors only. `opc lint` has remarks, with codes `LNT-n`, levels in the manifest, and `@allow(lint, "reason")` where one is wrong (ATT-17). The
library keeps every one of them that is on by itself, apart from seven places with a reason.
**Reasons.** An agent acts on what it is told, so a wrong remark costs a wrong change. The analysis of values reports only what is so on every run (`always_traps`,
`known_condition`), and is silent about what may be. Over all tests, benchmarks and 75 modules of the library, no remark was found that is not true.
**Consequences.** + `needless_effect` found 11 clauses in the library that asked callers for effects that nothing had. − What only a chain of calls shows is not found.

### TD-164: Documentation is data first

**Status:** Accepted.
**Decision.** `opc doc` makes one model of a module, and from it pages, JSON and text. Pages are plain files with a search that needs no server. Examples that say
`opoka` are programs, and `opc doc --test` runs them.

### TD-165: The language server is part of the compiler

**Status:** Accepted.
**Context.** The AI Interaction Protocol addresses declarations and nodes; the Language Server Protocol addresses positions in files. ARCHITECTURE.md had planned separate
tools.
**Decision.** `opc lsp` is a thin layer (`opoka-lsp`) over the same workspace. After a change it checks the package again, with the store of TD-065. An index says for every
name what it stands for, from the typed bodies and from the paths in the tree. For completion, the unfinished word is taken out, so that the rest parses, and the checker is
asked for the type of one expression. A new name is tried on the whole package before it is offered.
**Reasons.** One program to install, and never two answers to one question.

### TD-166: Variables in debuggers cost speed, so they are asked for

**Status:** Accepted. Extends TD-016.
**Decision.** Functions and lines are in every build. With `--debug`, each variable that the source names keeps its slot in the stack frame, and DWARF describes it with its
type. Without it, slots become values (`promote`), as before.
**Reasons.** The usual build without `--release` is for running tests quickly. A location list for values in registers would show many variables as gone.


## Decisions of Phase 11

How everything is tested, and what the campaigns found, is in [TESTING.md](TESTING.md).

### TD-167: The fuzzer changes trees, and an oracle asks for more than no crash

**Status:** Accepted.
**Context.** A fuzzer that changes bytes hardly gets beyond the parser. Generators from a grammar make programs that are well formed and mean nothing.
**Decision.** `compiler/fuzz` changes the programs of `tests/run` as trees, guided by coverage: nodes of one program go into another at places of the same kind. Each result is
checked for the round trip, for messages that blame the compiler, for places and fixes inside of the text, for anything undefined in accepted programs, and for the same results in
the graph, LIR and optimised LIR. It is built with the usual compiler, whose own LLVM has the passes for coverage.
**Reasons.** The tests already use the language well, and what lies near them is most like what a model writes with a mistake.
**Consequences.** + The first hour found that a name that nothing declares passed silently in some places. − It is slow, at about 12 programs in a second, because every one is run.
It has a workspace of its own, so that the usual build does not need it.

### TD-168: Whole programs at random have a twin in Rust

**Status:** Accepted. Extends TD-067.
**Decision.** `tests/tools/programs.py` writes each program twice, with types, traits, closures, iterators and failures, and compares results and traps in four ways to run it.
**Alternatives.** Programs in Opoka only, compared between its own ways to run, as Csmith does for C. That cannot see a mistake that all ways share, such as a wrong rule in the
checker or in MIR.

### TD-169: Tests say what they do not cover

**Status:** Accepted.
**Decision.** Three tests are about the tests: each feature in the table of node kinds is in a program that runs; each code in the compiler's sources has a program that gets it;
each name in the guide is used somewhere. Exceptions are listed with a reason, and an exception that is no longer one is an error. Coverage of lines is a tool to look with, and
has no threshold.
**Reasons.** A threshold rewards tests that reach lines and check nothing.

### TD-170: Proofs where a mistake would be silent

**Status:** Accepted. Extends TD-079.
**Context.** The optimiser removes a check when the bounds of numbers say that it cannot fail. A wrong rule there makes a safe program do something undefined, and no message
tells anybody.
**Decision.** Those rules are proved for all numbers with Z3, in a copy that is held against the compiler's own answers. The ownership rules are tried on every
short function out of a set of statements, without exception.
**Alternatives.** Kani proves things about the Rust code itself; it could not be installed. A mechanised model of ownership is the better proof, and worth it when the rules
stand still. TESTING.md, §5, says what was looked at.

### TD-171: Arguments of types and traits are held against their parameters where they are written

**Status:** Accepted. Changes TYP-34, TYP-36, TYP-47, EFF-8.
**Context.** `Vec[u8, u8]`, `Ring[u8, &u8]`, `Holds[u8]` for an effect parameter, and `impl[T] Show for Point` were accepted without a word, and any use failed later in a way that
did not say why. When a type implemented a generic trait more than once, a call took the first implementation.
**Decision.** Each argument has the kind that its parameter wants and meets its bounds. Each parameter of an impl follows from its type and trait. The arguments of a call choose among
several implementations of one trait.
**Reasons.** A mistake is reported at the line that has it (P4).

## Decisions of Phase 12

### TD-172: Comparisons say how they are made, and compare results before times

**Status:** Accepted. Carries out TD-028.
**Decision.** One tool (`benchmarks/compare.py`) builds the same programs in five languages for the same oldest processor and with the same C library, stops if two of them
say different things, runs them in turn, and keeps the raw data in the repository. Kernels, where only the compiler counts, are kept apart from programs that use each language's own library. Large
programs for the compilers are generated, and every function in them is needed.
**Reasons.** Four mistakes in the measuring itself were found because a number looked odd (PERFORMANCE.md, §1). Two of them would have made Opoka look better than it is.
**Alternatives.** Programs of others, such as the Computer Language Benchmarks Game: they are tuned by hand, each in its own way.

### TD-173: Large programs are built in parts, on all processors, and the result depends on neither

**Status:** Accepted. Extends TD-065.
**Context.** All modules became one module of LLVM IR. LLVM inlined every private function with one caller, and its unroller is quadratic in the loops of a function: 1,000 functions took
64 s.
**Decision.** After our optimiser has inlined what is worth it, a program with more than 8,000 operations is divided by its files into parts of up to 5,000. They see each other's functions as hidden names,
which come from what is named and not from a count. Clang runs for all parts at once, and the object file of a part is kept by its text. The optimiser works on groups of functions that do not call each other;
none sees what the others become. If nothing at all has changed, only the linker runs.
**Reasons.** How a program is divided depends on the program alone, so it is the same to the byte on any number of processors. Small programs stay whole and get the same code as before.
**Alternatives.** Limits for LLVM's inliner and unroller: they are flags of one version. ThinLTO: it would do again what our optimiser has done.
**Costs.** Another program that is linked statically could have the same hidden name, so libraries and objects stay whole.
**Later.** What the optimiser makes of each function is kept as well (TD-177).

### TD-174: The library does in large steps what can be done so

**Status:** Accepted.
**Decision.** Texts are searched, compared and hashed eight bytes at a time; a source of elements fills the free space of a list by itself (`Elements.fill`); `Allocator` has `reallocate`, with a body that copies;
sorting merges from both ends without branches that depend on the data, and may trap if an order contradicts itself. `io.stdout()` and `io.stdin()` are things to write to and to read from, for buffers.
**Reasons.** The profile of each program that was slower than its counterpart in Rust led to one of them (PERFORMANCE.md, §3).
**Costs.** More `unsafe` code in six places of the library. `tests/run/pieces.op` compares each with the simplest way to do the same, for all short lengths.

### TD-175: A choice that our optimiser has made stays one

**Status:** Accepted.
**Context.** LLVM turns `select` back into a branch where it guesses that this is cheaper. In a merge, that doubles the time.
**Decision.** Every `select` goes to LLVM as `!unpredictable`. Our optimiser makes one only where nothing is known about which way is more likely.
**Evidence.** The 13 kernels became the same bytes with and without it; sorting records went from 101 to 53 ms.

### TD-176: Nothing short-lived is stored behind a `static` value

**Status:** Accepted. Changes MEM-24.
**Context.** A `static` value depends on nothing, so what was stored through one was followed nowhere: `*h = &x` for an `h: static &mut &u8` was accepted, and `h` could be used after `x` had ended. That is
undefined behaviour in safe code. No earlier campaign found it, because the generators of random functions never wrote `static` for a parameter.
**Decision.** What belongs to a `static` value, or is behind one, takes only what is `static`. A value that has no name is not seen again and is left out of the rule.
**Evidence.** The exhaustive test of short functions has a set of statements for `static` values (`small_scope.rs`). It finds the hole without this rule, and none with it.
**Not done.** `static &mut T` where `static &T` is expected would be handy. It was tried and opened another hole: the exclusive borrow could still be used after the shared one had been kept.
**Alternatives.** Types that carry `static` inwards through fields and borrows. That would refuse the same programs, with messages about types, and methods would still need the rule.

### TD-177: What the optimiser has made of a function is kept by all that it could see

**Status:** Accepted. Extends TD-065 and TD-173.
**Context.** After a change of one number, the optimiser went over the whole program again: 3.8 of 5.4 s. A mistake here would make a wrong program without a word.
**Decision.** The key of a function is a hash of everything within its reach before anything is optimised: its own code, all functions and data that calls, addresses and tables lead to, which of them are
optimised before it, and whether each has a single call. Names in it come from what is named and not from a count, and places are lines from the start of a function, so what only moves stays. The kept form is the
text of LIR; it is kept only if it reads back as the same function. All functions of a program are in one file, with those of the last build only. With `OPC_RECHECK=1`, the work is done anyway, and a difference is an error.
**Evidence.** `opoka-opt/tests/kept.rs` changes programs at random in 15 ways and compares each with a build from nothing: 1,600 changes of the test programs, with 648,000 functions of which 97 % were kept, and
6,000 small programs whose functions call each other in circles. There was no difference. Each of five parts of the key was left out once, and each time a test failed.
**Costs.** A change of a function that many can reach makes all of them again, although most would not have noticed. A key made of what the callees have become, instead of what they were, would stop earlier; it is
worth it only if a real program shows the need. Messages of traps have the line in them, so functions with such messages are made again when they move.
**Found on the way.** A function that calls itself several times was copied into its callers without an end, because a question that the inliner has asked once keeps its answer. An ordinary function of five lines could
keep the compiler busy for ever. Now such copies end at the size that a caller may have.

### TD-178: A choice is one value where text is written

**Status:** Accepted. Extends TD-120 and TD-155.
**Context.** `io.println(n > 1 ? "many" : "one")` was an error with the message "`Args` is expected here, and this is `Args`", and its certain fix did not help. The author of the language wrote it at once when he
solved the tasks of round 5 from the guide alone. A type that is `static` only because the first value is a literal is no longer asked of an inner choice: `c ? "-" : (d ? name : "1")`.
**Decision.** Where the parts of an f-string are expected, `c ? a : b` is checked as a value of its own, and then written like any other. A literal with braces in it stays a mistake, also in a choice.
**Costs.** Both values need the same type, so `n > 1 ? n : "none"` is an error. `n > 1 ? f"{n}" : "none"` is right.

### TD-179: Exclusive borrows are lent wherever their type is written, and never from behind a shared one

**Status:** Accepted. Changes MEM-15, which said that only arguments and receivers lend.
**Context.** A new comparison with Rust, in which nothing of a small set is left out, showed two mistakes:
- **A hole.** `change(h.r)` was accepted where `h` is an `&H` with a field `r: &mut S`, and in the same way `h.view.sort()` and `h.view[0..1]` as an argument. Two shared borrows of `h` gave two exclusive ones of the same value.
  `&mut *h.r` had always been refused. The step that lends an argument did not ask what the place is behind.
- **Right programs refused.** `f(w.n, w)` was an error, because reading `w.n` was thought to come after `w` is lent. It comes before, as MEM-16 says and as the machine code did.
**Decision.** Lending asks whether the place is reached exclusively, as `&mut` does. The ownership checker asks the same again for every write and every exclusive borrow, and finds the hole by itself if the types let it pass.
For the check, arguments are read before a later one lends something. A `let`, a `var`, an assignment, a field and a `for` lend too, if the type is written, and a `return` from behind a borrow: `let r: &mut S = s;` no longer takes `s` away.
**Evidence.** `tests/tools/short.py`: 40,000 functions with up to three arguments, 1,000 statements and sequences of up to six statements about borrows inside of structs. All differences to Rust have a reason that is written there.
`ownership.txt` has 14 new cases.
**Open.** `let l = &mut o; l.r = &mut s;`, where `o` was a parameter that is given away afterwards, is refused (MEM-24), although it is right.

### TD-180: The compiler uses mimalloc on Unix, and a cheap hash inside

**Status:** Accepted.
**Context.** In a profile of checking and lowering, a quarter of the instructions got and freed memory, and 8 % calculated SipHash, which protects maps from chosen keys that nobody chooses here.
**Decision.** `mimalloc` is the allocator of `opc` on Unix. It is written in C, which needs nothing new there, because Rust links with a C compiler anyway; on Windows the system's allocator stays. Maps inside the
compiler use `rustc-hash`.
**Evidence.** The large program of `PERFORMANCE.md`: checking 0.60 to 0.44 s, checking and lowering 1.26 to 0.89, with the optimiser 4.2 to 3.0, medians of 5 runs side by side. Memory rises by a fifth to a quarter.

### TD-181: What programs in the style of Rust need is repaired, and not only explained

**Status:** Accepted. Extends TD-157.
**Context.** Seven programs of 50 to 150 lines, written quickly with the habits of Rust, had 27 kinds of mistakes, and `opc fix` left most of them.
**Decision.** These have certain fixes now: the macros `println!`, `format!`, `vec!`, `assert_eq!` and others, `while let`, `+` and `+=` on texts, `&(a, b)` in patterns, names such as `Push` or `stackSize` (wherever the module
writes them), a `match` as the only argument of a call, a `Result` before `catch`, a `char` where a text is needed, and effects that an own private trait does not declare yet. `Ordering` is the one of `core.cmp`, unless there are atomics.
The library has more of what they expected: `or_default` for values that borrow, keys of maps as `&str`, `join` and `collect` for borrowed texts and characters, `core.mem.take`, `Option.unwrap_or_default`. `next` of an iterator may stand alone.
**Evidence.** After `opc fix`, five of the seven need two changes or fewer by hand, and those are real choices: a number that may not fit, a value that may be missing. `fixes.txt` has the cases.
**Open.** Blocks with a value in the arms of a `match`, closures without types, and an enum's variant with named and unnamed fields. Round 5 did not need the first two (TD-182).

### TD-182: `x is pattern`, and a `match` as an arm of another one

**Status:** Accepted. Adds SYN-47 and changes SYN-19, SYN-20 and LEX-9.
**Context.** Round 5 (`research/experiments/manual-checks`): three of four agents needed to ask whether a value is of one kind, and wrote a function of five lines or `matches!`. The compiler, which phase 13
writes in Opoka, has `matches!` 646 times. One agent wrote `=> match y { .. }` as an arm, and a closure that allocates for a bound that says nothing of effects.
**Decision.**
- `value is pattern` gives a `bool`. It stands where a comparison can, binds no names, and is checked and compiled as a `match` with two arms, so nothing new exists below the types. It never takes a linear value apart, as `match` does. `not (x is P)` needs its parentheses, like `not (a == b)`.
  `is` is a keyword, but not behind `.` and `fn`, because methods have this name, also in the library.
- An arm can be a `match`. In one that gives a value, it gives the value; elsewhere canonical form writes the block around it.
- `opc fix` writes `is` for `matches!`, `not (x is P)` for `x is not P`, the missing effects of a closure's own clause, and `Fn(..) effects [..]` in the bound of a function that has these effects itself or is private. A clause that somebody has written stays a question.
**Alternatives.** *Names from the pattern*, as `if let` has: they would exist only where the test is `true`, which `and`, `or` and `not` make hard to see; `match` and `orelse` cover it. *`==` with a pattern on the right*: `x == Option.some(n)` compares today.
*A bound without a clause has the effects of its function*: a function could then not hand its closure to another one with a plain bound any more.
**Not taken up.** Blocks with a value in arms and closures without types (TD-181): none of 24 programs had them. Named fields without names in a call: `opc fix` repairs them without a question, and one form stays.
**Found on the way.** The library is read without the checks of its form, so the new keyword silently took a method out of `BTreeMap` until the tests ran.

### TD-183: The compiler in Opoka is translated from the one in Rust

**Status:** Accepted. Carries out TD-025 and ARCHITECTURE §12.
**Context.** Phase 13 wants a compiler for Opoka in Opoka. The one in Rust has about 40,000 lines and changes often.
**Decision.**
- A tool, `compiler/port`, writes the Opoka sources from the Rust sources. Each crate that a compiler needs becomes one module of the package `selfhost`. The tool knows types, methods and what closures capture from the libraries of rust-analyzer, so nothing is guessed from
  names. What Rust's library has and Opoka's does not is in `selfhost/src/support.op`, and a few functions are written by hand (`compiler/port/by-hand`).
- **The compiler in Rust stays the source, the reference and the way back.** Nobody edits the generated modules. A change is made in Rust, tested there, and translated (`compiler/port/translate.sh`).
- The proof is comparison. Every stage has a text form, and both compilers have to write the same bytes: MIR, LIR, LLVM's text, and every message.
- The Opoka compiler writes text for LLVM, and Clang makes machine code of it. Cranelift is a library in Rust, so there is no second backend here.
- The syntax trees stay in memory for ever (`Box.leak`). In Rust, `'a` means “borrowed from the trees” in all later stages, and here that is `static`.
**The criteria of TD-025** (2026-12-27): (1) the specification covers what the sources use: 369 rules, some with new text (TD-184). (2) All tests of the reference compiler pass. (3) The campaigns ran again with the rules of TD-184 and found nothing ([TESTING.md](TESTING.md), §8).
(4) What the compiler needs of `core`, `alloc` and `std` is there and tested. (5) `builds_are_reproducible` builds twice and compares.
**Evidence.**
- `selfhost/bootstrap.sh`: stage 1 (made by the compiler in Rust), stage 2 (made by stage 1) and stage 3 (made by stage 2) are equal, bit for bit. So the diverse double-compile agrees too: a compiler in Rust and one in Opoka make the same program of the same source.
- 76 programs, five stages each: 380 of 380 are the same as from the compiler in Rust. 322 wrong programs of the tests and 1,200 damaged ones, with 3,156 messages: every message is the same. Syntax trees of 2,337 files: the same.
- A compiler for ARM that the Opoka compiler has made runs under QEMU and makes the same code there, for both machines.
**Alternatives.** *Write a new compiler by hand*: it would differ from the reference in many small ways, and each would have to be found. *Rewrite the Rust compiler to be simpler to translate*: a few dozen places were changed, each without a change of behaviour.
**What it showed.** A program of 78,000 lines is the hardest test that the language has had. It found five mistakes in the compiler (CHANGELOG), and that `static` data was awkward to use, which TD-184 mends.
**Open.** The Opoka compiler has no cache between builds, no Cranelift, no packages with dependencies, no linter and no language server. It needs more time than the one in Rust ([KNOWN_LIMITATIONS.md](../KNOWN_LIMITATIONS.md)).

### TD-184: `static` goes inside, and nothing is stored where there is no room

**Status:** Accepted. Extends TD-178; changes TYP-29, SYN-37 and MEM-24.
**Context.** The translated compiler keeps borrows of static data in lists, maps and closures everywhere. `static` was a word around a whole type, so `Vec[static str]` and an iterator over static data did not fit together, and each closure had to say `static` in full.
A function that hands a `&mut F` to `map` was refused, although a closure cannot store anything there.
**Decision.** `static` of a compound type is `static` of its parts, where the type only gives out what it holds (variance, calculated from the fields). Values that last get the `static` type by themselves; a value that says more fits where less is asked. The
rule for stores (MEM-24) leaves out places that cannot take a borrow: a type parameter that can only be called, an object whose trait stores nothing, and what holds no borrows.
**Alternatives.** *Lifetime parameters*: TD-035 decided against them, and the compiler did without. *Let the program write conversions*: hundreds of places.
**Evidence.** `tests/run/forever.op`, `ownership.txt`, and the 78,000 lines themselves. Two closures of one type that change places behind a trait are still refused, which the first version of the rule missed until a test showed it.

### TD-185: Every rule has evidence, and the interpreter keeps its promise about unsafe code

**Status:** Accepted. Carries out TD-023 in part; changes UNS-10.
**Context.** Phase 14 asked of each rule which test shows it. 131 of 369 were named in none. Tests written from their text alone found that `MOD-13`, `EFF-3`, `CMP-9` and
`TYP-25` promised what the compiler did not do, and that UNS-10 said more than was true: the interpreter did not notice memory that nobody had written, a `bool` that was 3, a wrong
alignment, or an access just behind a variable.
**Decision.**
- `opspec.py check` fails if a rule is neither named in a test nor in `specification/evidence.txt`, which gives the test or the reason why there is none.
- Each byte of the interpreter's memory has a state: empty, written, or a gap. Gaps of 32 bytes keep the variables apart whose addresses are taken, so a pointer that leaves
  its variable is noticed. Alignment and presence are checked where a pointer becomes a borrow or a view, and `bool`, `char` and tags where they are read.
- The aliasing rules (UNS-6) are not checked by this. TD-188 does it.
**Cost.** Tests run 5 to 15 % slower in the interpreter.
**Evidence.** `tests/undefined`: one program for each kind. All other tests still pass, so the library's unsafe code does none of this in them.

### TD-186: Advice must lead somewhere

**Status:** Accepted. Extends TD-052 and TD-069.
**Context.** An agent takes the compiler's first advice. A tool that does the same with 388 wrong programs of the tests and 2,500 strange ones of the fuzzer went in circles with 45 of the strange ones, or
ended with a program that could not be parsed. Several of these fixes were graded `auto`.
**Decision.** Following the first fix of the first problem, again and again, must never lead to a program that was there before, nor from one that parses to one that does not. A test does this with
every wrong program that there is, and `tests/tools/repairs.py` with others. `opc fix` tries the certain fixes together, and one by one if that does not work; a fix may show problems of a later
stage that the first one had hidden.
**Evidence.** The same programs again: none in a circle, none broken.

### TD-187: Vectors are a type of the library

**Status:** Accepted. Carries out TYP-25; ends the wait of ARCHITECTURE §8 for vectors.
**Context.** The specification had `Simd[T, N]` from the beginning, and the language had not. LIR and the backends know vectors of 16 bytes.
**Decision.** `core.simd.Simd` is a struct with an array, and its methods are loops over the lanes. The compiler does two things for it: `+` and the other operators call the methods of two traits, as
they do for numbers of any kind (TD-132), and its values are copied as vectors of 16 bytes and not as words, so that LLVM still sees lanes. Sums and differences note for all lanes at once what does
not fit, and look at it once. `==` gives one `bool`, as everywhere; `less`, `at_most` and `same` give a `Mask`.
**Alternatives.** *Operations on vectors in MIR and LIR*, one for each: twelve places to change for each operation, and it would be needed for speed with Cranelift only. *A `Mask` from `<`*: then `==` would mean something else for one type.
**Evidence.** `tests/run/vectors.op` compares each operation with single numbers for six types, in every way of running. `benchmarks/vectors.op`, 16 lanes, SSE2: a dot product takes 80 ms and the
plain loop 530; a wrapping sum 35 and 150; the Mandelbrot set 37 and 86; a checked sum 143 and 151; counting 130 and 155.
**Consequences.** Products of whole numbers are checked one by one. Cranelift calculates single numbers.

### TD-188: Loans say who may use memory

**Status:** Accepted. Carries out TD-023 for UNS-6.
**Context.** Opoka tells LLVM that what a function gets by `&mut` is used by nobody else, and what it gets by `&` does not change (`noalias`, `readonly`). Unsafe code can break that promise, and then
optimised code does something else than was written. Nothing noticed it. The rule itself was two sentences.
**Decision.** The interpreter keeps loans (`opoka-interp/src/loans.rs`): one for each borrow that is made from a raw pointer, and one for each borrow, view or `str` that a function gets, until it returns. The conditions are the same as
those for LLVM's promises (`facts` in `opoka-lower/src/unit.rs`). Each eight bytes of memory can say through which loan the pointer in them was made. An access that conflicts with a loan of a running function is an error at once; any
other loan is lost for these bytes, and an error only if it is used again. UNS-6 has the rule in full.
**Alternatives.** *A state for each byte and borrow, as in Tree Borrows*: it also covers each `&mut` in safe code, which Opoka's ownership check has already ordered, and costs far more. *Loans for function parameters only*: that is all that
machine code relies on today, but a borrow that is used after its pointer is a mistake too, and other optimisations may rely on it later. *What a pointer did before counts for a borrow that is made from it*: the first version did this,
and complained about `std.task`'s channel, where a raw pointer is kept over a pause. Raw pointers may alias freely, so each borrow from one begins anew.
**Evidence.** `tests/undefined/aliases.op`: 8 kinds of mistakes, each with the place, and the place of the other use. `tests/run/aliases.op`: what is allowed. No complaint about the whole library, all examples and tests, 40 random programs of `programs.py` with 480 cases and 281 random
functions of `behaviour.py`, some with pauses. The only complaint was the one above, about the first version of the rule.
**Consequences.** Nobody knows the loan of a pointer that was made from a number, that was put together byte by byte, or that comes from an atomic, so what is done through it is not checked. Programs in the interpreter take up to a quarter longer, and
lists that are sorted in it half as long again.

### TD-189: Assembly that is not `pure` can say that it does no `io`

**Status:** Accepted. Extends HW-3.
**Context.** The heap of a kernel holds interrupts back while it is used. That is assembly, and assembly had the effect `io` unless it was `pure`. An allocator may only have `alloc`, and giving memory back has no effect at all (MEM-26, EFF-12). So no
allocator written in Opoka could be safe against interrupts. `pure` would have been a lie: the optimiser may remove or move such assembly.
**Decision.** The option `noio`. Only the checker of effects asks for it. The optimiser finds out by itself what functions do (`opoka-lir/src/effects.rs`), and goes on taking such assembly as something that stays where it is.
**Alternatives.** *Library functions for interrupts*: only for this one need. *Allocators with more effects*: then everything that uses memory would have them.
**Consequences.** One more promise that nobody checks, but it stands in an `unsafe` block, which has to say why.

### TD-190: Constants count as literals for effects

**Status:** Accepted. Extends EFF-5.
**Context.** `x / 4096` could not trap and `x / PAGE` could, so code that must not trap repeated numbers or went around the operator. A kernel does both all the time.
**Decision.** A constant whose value is written with integer literals, other such constants and arithmetic counts as a literal: as a divisor, as how far to shift, as an index of an array, and in calculations of its own. What would trap in such a calculation stays an effect, and is no error as with literals: `PARTS > 9 ? list[PARTS - 9] : ..` is
right.
**Alternatives.** *All constants, also those from functions*: the effects of a function would then need the evaluator, which itself needs functions that are checked.
**Consequences.** Another value of a public constant, such as 0, can give those who divide by it an effect that they do not declare. Lengths of arrays already depend on values in the same way.

### TD-191: The language is called Opoka

**Status:** Accepted. Carries out TD-048.
**Context.** Until 2026-12-30 the working name was AXIOM. That is the name of a computer algebra system, of at least one other programming language, and of several tools for code that AI writes.
**Decision.** *Opoka* is Polish for bedrock: the ground on which something is built. The compiler is `opc`, source files end in `.op`, and variables of the environment begin with `OPC_`.
**Alternatives.** *Overt*, for a language in which nothing is hidden: other languages for AI have that name already. *Candor*: a language since 2012. *Rygor* (Polish for rigour): a template for projects with coding agents.
**Consequences.** All new spellings are as long as the old ones, so columns and layout stayed. The hashes of programs and packages have other values than before, and caches of older compilers are not used.

### TD-192: WebAssembly with 64-bit addresses is a target

**Status:** Accepted. Changes TD-106.
**Context.** Programs in Opoka could not run where most people would try one: on Windows, or in a browser. TD-106 left WebAssembly out because nobody needed it. Now somebody does: a game that has to run in a browser.
**Decision.** `wasm64-none`, through LLVM. It is a machine without a system: the page is its host, gives it functions as imports, and calls what it exports. `--shared` makes a module without a start, which is what a page needs.
**Alternatives.** *Machine code for Windows*: its own rules for calls, its own format of files, and its own ways to handle exceptions, for one system. *32-bit addresses*: they would run in Safari too, but the compiler assumes 64 bits in many places (`TARGETS.md`, §8).
*`wasi`*: an interface for programs outside of browsers.
**Evidence.** All tests in `tests/run` pass in Node 22, as they are and optimised, and so do the programs of `tests/freestanding`. Structs, unions and numbers of 128 bits travel to and from Clang's code (`tests/ffi/values`).
**Consequences.** + Programs run on every system that has a new Chrome, Edge or Firefox. − Not in Safari, until it has 64-bit addresses. − No threads: they need memory that several workers share. The support functions grew by five for numbers of 128 bits.

### TD-193: Programs can check and run Opoka with the compiler in Opoka

**Status:** Accepted.
**Context.** A program may let its users write rules for it, such as formulas. That needs a language, a checker and something that runs it safely. Opoka has all three, written in Opoka, and only the command line of that compiler uses a system.
**Decision.** `selfhost/src/live.op`. A text becomes LIR for `x86_64-linux`, whatever the program runs on, and the interpreter of LIR runs it. That one checks every access to memory, counts steps, and asks a trait for everything outside, where only memory and text for the output are. Numbers go in and one comes
out.
**Alternatives.** *The interpreter of graphs*: it borrows the checked program, so a program could not keep it. *WebAssembly for the text too*: much faster, and possible later, since LIR is the input for that as well.
**Evidence.** `tests/browser/live`: ten texts, right and wrong ones, and eleven kinds of nonsense up to 16 KiB, with the stack of a browser. Three mistakes came out: each check kept 3 MB of the library for ever, a call of a C function with more parameters than its declaration names stopped the
interpreter of LIR, and fixes for thousands of errors on one line took minutes.
**Consequences.** + The compiler in Opoka has a use of its own. − The first check takes half a second, because the library is read then. − Each text stays in memory.

### TD-194: Programs for Windows need nothing but Windows

**Status:** Accepted. Changes TD-106.
**Context.** Most people who play or try something have Windows, and a program for it is one file that starts with a double click. TD-192 had put this off for the browser, which cannot be closed, cannot always fill the screen, and does not run in every program that shows pages.
**Decision.** `x86_64-windows`, through LLVM and `lld-link`, without a C library. `std.sys` stays as it is: the functions of POSIX that it calls are written in Opoka on `kernel32` and `bcrypt` (`std.windows`), and the compiler adds those that a program asks for, as it does with
`core.support`. Libraries for the linker are made from the DLLs themselves, so nobody has to install Microsoft's.
**Alternatives.** *MinGW*: a C library with its own translation of POSIX, 100 KB more in each program, and one more thing to install. *Microsoft's C library*: its files may not be handed on, and `opc` could not make programs for Windows on Linux. *A second `std.sys` for Windows*: faster in places, but each
module above it would have two ways to go wrong. *Cranelift too*: it can write such files, but debugging there needs PDB files, and nobody has asked for it.
**Evidence.** In Wine 9, all of `tests/run` and `tests/hosted` passes, as it is and optimised, the examples write what they write on Linux, and values travel to and from Clang's code. The same page looks the same in Chrome and in the window. A tone of 1000 Hz was recorded: no other sound in it above a billionth of its power, and
no gap in 2 seconds.
**Consequences.** + A program with pictures and sound has 75 KB. + `opc` makes it on Linux. − `std.net` fails there. − Wine finds other mistakes than Windows does; each new part has to be tried on both.
