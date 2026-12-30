# E1: token cost of candidate notations

**Status:** complete (Phase 1). **Question:** for one fixed program, how many
tokens does each candidate way of writing Opoka cost an AI model, compared with
Rust, C and Zig? **Feeds:** TD-002, TD-003 and TD-004 in
[`../../../TECHNICAL_DECISIONS.md`](../../../TECHNICAL_DECISIONS.md).

## What was measured

One program, about 40 lines of Rust: a struct, an enum with payloads, an error
type, a loop with checked addition and error propagation, a `match` with
destructuring, integer conversions, and a generic function with a trait bound.
It was written 14 ways:

| Kind | Files | Notes |
|---|---|---|
| Real languages | `01-rust.rs`, `02-c.c`, `03-zig.zig` | Each compiles and passes the same behaviour test (`check-real.sh`). C23 has no generics, so `max` is a macro. |
| Candidate Opoka text notations | `10`–`15` | Hand-written, information-equivalent sketches. **Illustrative only, not Opoka syntax.** |
| Structured encodings of an explicit AST | `20-op-ast.sexpr`, `generated/21`–`24` | The JSON files are derived mechanically from the S-expression, so all five carry the same tree. |

Four tokenizers from three vendors are used: OpenAI `o200k_base` and
`cl100k_base`, Meta Llama 3 and Anthropic's legacy (pre-Claude 3) tokenizer.
Current Claude and Gemini tokenizers are not published, so they could not be
included. Llama 3 extends the `cl100k_base` vocabulary, so on ASCII code its
counts match `cl100k_base` exactly. In practice that leaves three independent
tokenizer families for code.

The script also records two structural numbers: the longest run of touching
closing delimiters (`)))`), and the longest run separated only by whitespace.

## Results (o200k; all four tokenizers are in `results.md`)

| Notation | Tokens | vs Rust (mean of 4 tokenizers) |
|---|---:|---:|
| Rust | 251 | 1.00 |
| C23 | 353 | 1.43 |
| Zig | 266 | 1.06 |
| AX keyword + braces | 247 | 0.99 |
| AX keyword + braces + effect clauses | 255 | 1.02 |
| AX indentation-based | 227 | 0.90 |
| AX Lisp-style | 246 | 0.97 |
| AX terse ASCII sigils | 173 | 0.71 |
| AX Unicode symbolic | 277 | 1.03 |
| Explicit AST, S-expression | 513 | 1.99 |
| Explicit AST, JSON arrays, minified | 672 | 2.52 |
| Explicit AST, JSON objects, minified | 1,233 | 4.61 |
| Explicit AST, JSON objects, pretty | 2,805 | 10.89 |

Per construct, ASCII spellings were never more expensive than their Unicode
equivalents. Across the 17 pairs tested, total cost rose from 51 to 63 tokens
(o200k), 51 to 58 (cl100k), 51 to 57 (Llama 3) and 52 to 66 (legacy Anthropic).
Mathematical angle brackets were the worst case: `Vec⟨T⟩` costs up to 8 tokens,
where `Vec<T>` costs 3. NFKC normalization, which the legacy Anthropic tokenizer
and some text pipelines apply, silently rewrites `ℤ64` to `Z64`.

## What this does and does not show

1. **Symbolic compression does not save tokens.** The Unicode notation uses 29%
   fewer characters than Rust but costs about the same or more tokens, and it is
   fragile under normalization.
2. **The only large saving came from meaningless sigils** (about 29%). Published
   evidence suggests that kind of saving is paid for in reliability on a
   language the model has never seen. That trade is assessed in `RESEARCH.md`
   §5; E1 itself does not measure it.
3. **Writing the AST directly is 2× to 11× more expensive** than writing a
   surface syntax. It also produces long runs of closing delimiters: up to 16
   touching closers in minified JSON objects, against 2 in Rust.
4. **Explicit effect clauses cost about 3%** (8 tokens for 3 functions).
5. **Indentation-based syntax saves about 10%** over braces. The cost of that
   choice is discussed under TD-004.

**Threats to validity.** This is one small program, so read directions, not
precise magnitudes. The candidate notations were designed by hand, and other
choices would move their counts by a few percent. Token count is not generation
reliability; that needs E2 (planned; see `RESEARCH.md` §8). No current
proprietary tokenizer could be included.

## Reproduce

```sh
npm ci              # installs the three pinned tokenizer packages
node measure.mjs    # rewrites generated/, results.json, results.md (deterministic)
sh check-real.sh    # compiles and tests the Rust, C and Zig samples
```

`check-real.sh` needs `rustc`, `clang` with C23 and `<stdckdint.h>` (Clang 18
or later), and optionally Zig (`pip install ziglang`). Tested with Rust 1.97.0,
Clang 18.1.3, Zig 0.17.1 and Node 22.23.5.
