# 02. Lexical structure

*Draft 0.1. Normative.*

The lexer turns a source file into tokens. The reference lexer is `Lexer` in
[tools/opspec.py](tools/opspec.py). Where this chapter and the reference lexer disagree, the
disagreement is a defect in one of them and is fixed before either is relied on.

Rationale: Opoka's tokens are deliberately conventional. Experiment E1 found that Unicode
symbols save no tokens with current tokenizers and that models write worse code in unfamiliar
notations (docs/RESEARCH.md F1, F3; TD-003). The tokens below are the ones models already
produce reliably. What is unusual is that look-alikes from other languages are reserved and
rejected (LEX-18), instead of being given a new meaning.

## 1. Characters and lines

**LEX-1.** A source file is UTF-8 text. A byte-order mark is not allowed. *Checked by opspec,
as a non-ASCII character under LEX-3.*

**LEX-2.** Lines end with LF (U+000A). A carriage return (U+000D) anywhere in a file is an
error. *Checked by opspec.*

**LEX-3.** Outside comments and the contents of character, string, byte-string and f-string
literals, a source file contains only ASCII: space, horizontal tab, LF and the printable
characters U+0021 to U+007E. *Checked by opspec.* Identifiers are therefore ASCII. Text in
other scripts belongs in string literals and comments.

**LEX-21.** Comments and the contents of literals must not contain invisible control
characters or bidirectional controls. Those are the C0 controls other than tab, DEL and the C1
controls, U+061C, U+200E, U+200F, U+202A to U+202E and U+2066 to U+2069. Such characters can
make code display differently from how it compiles ("Trojan Source", CVE-2021-42574). A literal
that needs one writes it as an escape. *Checked by opspec.*

**LEX-4.** Space, horizontal tab and LF are whitespace. Whitespace separates tokens and has no
other meaning. There is no significant indentation, and no semicolon is inserted
automatically. Canonical form fixes all whitespace (chapter 03 §9).

## 2. Comments

**LEX-5.** A comment starts with `//` and ends at the end of the line. A comment that starts with
`///`, but not `////`, documents the declaration after it: an item, a member of a trait, an impl
or an `extern` block, a field, or a variant. A comment that starts with `//!` documents the
enclosing module and appears only before the first item. A doc comment anywhere else is an
error. Opoka has no block comments, and `/*` is a reserved token (LEX-18). *Checked by opspec,
except where doc comments may appear, which the compiler checks.*

## 3. Tokens

**LEX-6.** The lexer reads the longest token that starts at the current position (maximal
munch). There is one exception. Directly after a `.` token, a digit sequence is always an integer
token, never a float, so `t.0.1` is two tuple-field accesses. *Checked by opspec.*

**LEX-7.** An identifier matches `[A-Za-z_][A-Za-z0-9_]*` and is not a keyword. A lone `_` is the
wildcard keyword. Identifiers are case-sensitive. Naming conventions are syntax rules
(SYN-46). *Checked by opspec.*

**LEX-8.** The words in the table below are keywords. They are reserved everywhere and cannot be
used as identifiers. *Checked by opspec. `check` verifies that this table equals the keyword
set derived from the grammar.*

<!-- keywords:start -->
| Category | Keywords |
|---|---|
| Items and declarations | `fn` `struct` `enum` `union` `trait` `impl` `type` `const` `static` `use` `as` `extern` `pub` `internal` `linear` `ref` |
| Signatures and types | `fails` `effects` `effect` `in` `safety` `requires` `ensures` `unsafe` `dyn` `mut` `self` `Self` |
| Statements | `let` `var` `if` `else` `match` `for` `while` `loop` `label` `break` `continue` `return` `fail` `defer` `asm` |
| Expressions | `and` `or` `not` `is` `try` `await` `orelse` `catch` `true` `false` |
<!-- keywords:end -->

**LEX-9.** Some words have a special meaning only in one position and are ordinary identifiers
everywhere else:

- the effect names `alloc`, `trap`, `block`, `suspend` and `io` inside `effects [...]`;
- the operand kinds `out`, `inout`, `lateout` and `options` inside `asm(...)`;
- `result` and `old` inside contracts (chapter 12);
- `union`, `var` and `is`, which are keywords everywhere but directly after `.` and after `fn`, so
  `a.union(b)`, `env.var("HOME")` and `a.is(b)` are ordinary calls;
- `label`, which is a keyword only directly before a name, as in `label outer for ..`;
- `effects`, `fails`, `safety`, `requires`, `ensures`, `internal` and `linear`, which are names
  directly after `.` and `fn`, before `and`, `or`, `orelse`, `catch` and `in`, and before one of
  `: = ; , . ) ] { } < > + / % ? | ^`, and all but `requires` and `ensures` also before `- * &`, so `requires: Vec[String]` is an ordinary field;
- attribute names after `@`;
- `never`, which is a type (TYP-11), and `todo`, which has its meaning only as a call (SYN-39).

Keeping them out of the keyword set keeps common names such as `read`, `out`, `block` and
`result` usable.

## 4. Numeric literals

**LEX-10.** An integer literal is decimal (`255`), hexadecimal (`0xff`), octal (`0o377`) or
binary (`0b1111_1111`), optionally followed by a type suffix. Hexadecimal digits may be written
in either case, and the prefixes are lower case. A single `_` may separate two digits. A
literal cannot start or end with `_` or contain `__`. The suffix is `_` followed by a type:
`_i8` to `_i128`, `_u8` to `_u128`, `_isize`, `_usize`, or `_iN` / `_uN` for an
arbitrary-width integer type (chapter 04). *Form checked by opspec. Whether the width exists and
the value fits its type is checked by the compiler.*

**LEX-11.** A float literal has digits on both sides of the point, an optional exponent and an
optional `_f32` or `_f64` suffix: `1.0`, `0.5e-3`, `2.0_f32`. The forms `1.`, `.5` and `1e3`
are not float literals. *Checked by opspec.* A missing digit after the point gets a repair
hint.

**LEX-12.** A numeric literal must not be followed directly by a letter, digit or `_` that is not
part of a valid suffix. `3u8`, `1st` and `0xg` are errors, and `3_u8` is correct. *Checked by
opspec.*

## 5. Character, string and byte literals

**LEX-13.** A character literal is `'` followed by one Unicode scalar value or one escape, then
`'`. Its type is `char`. A character literal cannot contain a raw `'`, `\` or LF. *Checked by
opspec.* A `'` followed by a name, as in Rust's `'a`, is an error, and its hint explains
dependence clauses (chapter 05).

**LEX-14.** These are the escapes in character, string and f-string literals:

| Escape | Meaning |
|---|---|
| `\n` `\r` `\t` `\0` | LF, CR, tab, NUL |
| `\\` `\'` `\"` | backslash, single quote, double quote |
| `\xNN` | the byte NN; in character and string literals NN must be at most `7f` |
| `\u{N}` | the Unicode scalar value N, with 1 to 6 hexadecimal digits, not D800 to DFFF, at most 10FFFF |

Any other `\` sequence is an error. *The forms are checked by opspec. The value limits are
checked by the compiler.*

**LEX-15.** A string literal is `"` followed by characters and escapes, then `"`. It cannot
contain a raw `"`, `\` or LF, so it spans one line. Its type is `static str`, a view of
static UTF-8 data (chapter 04). Version 0.1 has no raw or multi-line strings and does not join
adjacent literals. *Checked by opspec.*

**LEX-16.** A byte-string literal is `b"` followed by printable ASCII characters (U+0020 to
U+007E, except `"` and `\`) and the escapes of LEX-14 other than `\u{...}`, then `"`. In a byte
string `\xNN` may be any byte. Its type is `static Span[u8]`. A byte literal is `b'` followed by one
such character or escape, then `'`, as in `b'a'`, `b'\n'` and `b'\xff'`. In it a raw `"` is allowed and
a raw `'` is not. It is an integer literal of type `u8`: `b'a'` is the number `97_u8`. *Checked by
opspec.*

**LEX-22.** A C-string literal is `c"`, then the text of a string literal (LEX-15), then `"`. It is a
string as C has it: the text in UTF-8, and one zero byte behind it, which the compiler adds. An
escape in it cannot stand for a zero, because C would take that for its end. Its type is
`static core.c.CStr` (FFI-9). *Checked by opspec.*

## 6. f-strings

**LEX-17.** An f-string literal `f"..."` contains text and interpolations:

- Text follows the rules of LEX-15. `{{` and `}}` stand for literal braces, and a single `}`
  in text is an error.
- An interpolation is `{`, then an expression (chapter 03 §5), then an optional format
  specification, then `}`. The specification starts at the first `:` that is not inside
  parentheses or brackets and does not belong to a `?`, and runs to the closing `}`. It cannot contain `}`, `"` or LF.
- An interpolation can contain other literals, such as `f"{name orelse "?"}"`, but no other f-string,
  no braces and no line break. To format the result of a more complex expression, bind it to a name
  first.

The lexer produces the token sequence `FSTRING_START`, then any number of `FSTRING_TEXT`
tokens and interpolations, then `FSTRING_END`. Each interpolation is `FSTRING_OPEN`, the
expression's tokens, an optional `FSTRING_SPEC` and `FSTRING_CLOSE`. *Checked by opspec.*

An f-string's value is a `fmt.Args`, not a `String`. It borrows its operands and formats them
only when it is written somewhere, so formatting does not allocate unless the program asks for
a `String` with `String.format(f"...")` (chapter 04). The syntax of format specifications
belongs to `core.fmt`.

## 7. Reserved foreign tokens

**LEX-18.** These character sequences are tokens that are always errors. Each one has a meaning
in a language that models often confuse with Opoka, and the diagnostic gives the Opoka form:

| Token | Meaning elsewhere | Opoka |
|---|---|---|
| `&&` | logical and | `and` |
| `\|\|` | logical or, or an empty Rust closure | `or`; closures are `fn [..] (..) { .. }` |
| `!` (not part of `!=`) | negation, or a macro call `name!` | `not`; Opoka has no macros |
| `::` | path separator | `.` |
| `#` | attribute `#[..]`, or preprocessor | `@name(..)` |
| `$` | macro variable | not used |
| `/*` | block comment | `//` on each line |
| `++` `--` | increment, decrement | `x += 1`, `x -= 1` |

Because of maximal munch, a borrow of a borrow is written `& &x`, and subtracting a negated
operand is written `a - -b`, with the space. Canonical form inserts it. *Checked by opspec.*

## 8. Punctuation and end of file

**LEX-19.** The punctuation tokens are:

```
%  &  (  )  *  +  ,  -  .  /  :  ;  <  =  >  ?  @  [  ]  ^  {  |  }  ~
!=  %=  &=  *=  +=  -=  ->  ..  /=  <<  <=  ==  =>  >=  >>  ^=  |=  ...  ..=  <<=  >>=
```

*opspec derives this set from the grammar and checks it.*

**LEX-20.** The end of the file is the token `EOF`. A file does not have to end with a line
break, but its canonical form ends with exactly one LF.
