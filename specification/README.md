# Opoka 0.1 language specification (draft)

This directory is the normative definition of Opoka 0.1. It is implemented in [compiler/](../compiler/), except
for what [KNOWN_LIMITATIONS.md](../KNOWN_LIMITATIONS.md) lists. Every chapter is a draft.

**Status (2026-12-23):** all fourteen chapters drafted. 344 rules. 9 valid, 80 invalid and 2
prefix examples, and 69 executable examples in the chapters. Lark agrees with the reference
parser on every valid and chapter example, and on every example the grammar itself rejects, apart
from an error inside an f-string, which is one token for Lark.
Every cited rule is defined.

## Chapters

| Chapter | Subject | Rule prefixes |
|---|---|---|
| [01-overview.md](01-overview.md) | Scope, structure of a program, conformance, terms | none |
| [02-lexical.md](02-lexical.md) | Characters, tokens, literals, keywords, reserved foreign tokens | LEX |
| [03-syntax.md](03-syntax.md) | Grammar, precedence, statements, patterns, canonical form, foreign idioms | SYN, CAN |
| [04-types.md](04-types.md) | Types, generics, traits, conversions, inference | TYP |
| [05-memory.md](05-memory.md) | Ownership, borrows, views, dependence, allocation, layout | MEM |
| [06-effects.md](06-effects.md) | Effects in signatures and their checking | EFF |
| [07-errors.md](07-errors.md) | Failures, `Option`, traps, cleanup | ERR |
| [08-concurrency.md](08-concurrency.md) | Threads, tasks, atomics, the memory model | CON |
| [09-modules.md](09-modules.md) | Modules, packages, visibility, names | MOD |
| [10-compile-time.md](10-compile-time.md) | Compile-time evaluation, attributes, conditional compilation | CMP, ATT |
| [11-unsafe.md](11-unsafe.md) | Unsafe code, foreign functions, hardware access | UNS, FFI, HW |
| [12-contracts.md](12-contracts.md) | Contracts and holes | CTR, HOL |
| [13-representation.md](13-representation.md) | Trees, encodings, hashes, addresses, edits, limits | REP |
| [14-protocol.md](14-protocol.md) | The AI Interaction Protocol: methods, diagnostics, fixes, conformance | PRO |

Machine-readable parts:

- [grammar/opoka.ebnf](grammar/opoka.ebnf): the normative grammar.
- [grammar/opoka.lark](grammar/opoka.lark): generated from it for an independent parser. Do not edit.
- [examples/](examples/): programs that must parse, and [examples/invalid/](examples/invalid/):
  programs that must be rejected, each with the diagnostic it must produce.
- [representation/kinds.txt](representation/kinds.txt): the kinds of tree nodes, and the JSON Schema
  generated from it.
- [protocol/](protocol/): conversations that a protocol server must be able to hold.
- [tools/opspec.py](tools/opspec.py): the checker. [tools/replay.py](tools/replay.py) plays the
  conversations against a server.

## Rules and their identifiers

A rule is a numbered, normative statement. It starts a paragraph with its identifier in bold,
as in **SYN-9.** Diagnostics, tests, decision records and later chapters cite rules by
identifier, so an identifier is never reused. A withdrawn rule keeps its identifier and is
marked *Withdrawn*, with the reason.

The words *must*, *must not* and *may* are normative. Text that is not a rule (rationale,
examples, notes) is informative. Rationale cites the design principles P1–P18 in
[docs/DESIGN_PHILOSOPHY.md](../docs/DESIGN_PHILOSOPHY.md) and the decision records TD-nnn in
[docs/TECHNICAL_DECISIONS.md](../docs/TECHNICAL_DECISIONS.md).

Some rules say which tool checks them today. *opspec* means `tools/opspec.py` checks it now.
*Compiler* means that the compiler must check it. `opc check` already checks those that need no types;
the rest follows in Phase 4.

## Checking the specification

```sh
python3 specification/tools/opspec.py check          # grammar is LL(1); examples; keyword table; rule references
python3 specification/tools/opspec.py lark --verify  # the same examples through Lark's LALR(1) parser
python3 specification/tools/opspec.py next FILE      # is FILE a valid prefix, and what may come next?
```

`check` needs only the Python standard library. `lark --verify` needs `pip install lark`.
