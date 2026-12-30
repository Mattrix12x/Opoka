# 03. Syntax

*Draft 0.1. Normative, except where marked informative.*

## 1. The grammar

**SYN-1.** [grammar/opoka.ebnf](grammar/opoka.ebnf) is the normative grammar of Opoka 0.1, and it
is LL(1). This chapter explains it and adds the rules a context-free grammar cannot express.
A change to the grammar must keep `opspec.py check` (LL(1) with no conflicts, every example
parses, every invalid example is rejected with its stated diagnostic) and
`opspec.py lark --verify` passing. *Checked by opspec.*

Being LL(1) means a parser always knows what it is reading from the next token alone. That has
three consequences that matter for AI-written code (P5, P12):

- An error is reported at the first token that cannot continue a valid program, never later.
- The set of tokens that may come next is exact and cheap to compute (§11), which is what
  grammar-constrained decoding needs (docs/RESEARCH.md F5).
- No construct needs backtracking, symbol tables or unlimited lookahead to parse.

Lark builds an LALR(1) parser from the generated `opoka.lark` without conflicts. This is
independent evidence that the grammar is deterministic.

**SYN-2.** Every comma-separated list accepts a trailing comma. Canonical form decides when one is
written (CAN-7).

## 2. Files and items

**SYN-3.** A source file is a sequence of items followed by the end of the file. There are no
statements at the top level, and no item may appear inside a function body. A local helper is
written as a closure (SYN-37) or as a private item of the module.

**SYN-4.** Attributes are written immediately before the item, field, variant, trait member or
impl member they apply to. Chapter 10 defines the closed set of attributes and where each may
appear. *Placement checked by the compiler.*

**SYN-5.** Visibility is `pub`, `internal` or absent (private to the module), and chapter 09
gives its meaning. It may be written on items, fields and impl members. It must not be written
on an `impl` item or an `extern` block, whose members carry their own visibility. It must not
be written on trait members or variants either, which have the visibility of their trait or
enum. *Checked by the compiler.*

**SYN-6.** `use a.b.c;` imports exactly one item, and `use a.b.c as d;` imports it under another
name. There are no glob imports, no grouped imports and no relative paths. `pub use` re-exports
the item. Chapter 09 resolves paths.

**SYN-7.** The fields of structs and unions are named: `name: Type`. A struct with no fields is
written `struct Name {` LF `}`. There are no tuple structs. An enum variant has no payload, a
positional payload `parse(ParseError)`, or a named payload
`circle(center: Point, radius: u32)`. One variant never mixes the two. The grammar parses a named
payload entry as `type ':' type`, and the left side must be a bare identifier. A field named
`_` is allowed only in a struct with a bit layout (chapter 05). *Checked by the compiler.*

**SYN-8.** Constants and statics:

- `const NAME: T = expr;` defines a compile-time constant. The value may be omitted only for a
  trait member, which then requires every implementation to give one.
- `static NAME: T = expr;` defines immutable static data.
- `static var NAME: T = expr;` defines mutable static data, which only `unsafe` code may access
  (chapter 11).
- `type Name[params] = T;` defines a type alias. An alias is the same type, not a new one.

## 3. Functions

**SYN-9.** The parts of a function signature come in this fixed order, and each appears at most
once except contracts:

```
fn name[generics](parameters) fails Error effects [e1, e2] -> Result in deps
    safety "precondition"
    requires condition
    ensures condition
{ body }
```

A function type uses the same order: `fn(T, U) fails E effects [alloc] -> R`. There are no
`where` clauses: bounds are written in the generic parameter list, those of associated types too
(TYP-53).

Rationale: placing `fails` and `effects` before the arrow, as Swift places `throws`, keeps a
function type that appears as a result type unambiguous. In `-> fn(i32) -> i32 fails E` it would
be unclear which function fails. With the fixed order the grammar stays LL(1), and each piece of
a signature has a single place where a reader or a model looks for it.

**SYN-10.** The error type after `fails` is a path type: a named enum, struct or alias, possibly
with arguments, as in `fails ParseError` or `fails io.Error`. Borrows, tuples, arrays and function
types cannot be written there. To fail with one of those, name a type that holds it.

**SYN-11.** A dependence clause says which parameters a returned borrow or view may borrow from:
`-> &T in items`, `-> Span[u8] in self`, `-> &u64 in [a, b]`. One dependency is written bare and
several are bracketed. A dependency is a parameter name or `self`. With a `*` in front, as in
`-> str in *self`, it names what a parameter leads to that is a borrow or a view, without that borrow
itself (MEM-18). Canonical form writes those last. A result that borrows only static data has a `static` type instead, as in `-> static str` (chapter 04).
After the type of a `&mut` parameter, a clause says which arguments' borrows the referent may come
to hold, as in `fn push(&mut self in item, item: &T)`. Dependences are never inferred or elided.
Chapter 05 gives their meaning.

**SYN-12.** A receiver, `self`, `&self` or `&mut self`, may only be the first parameter of a trait
member or impl member. Every other parameter is `name: Type`, and parameter names are distinct.
Parameters have no default values. No function in Opoka is variadic; a declaration of a function
of C can end its parameters with `...` (FFI-7). *Checked by the compiler.*

**SYN-13.** A function without `->` returns the unit type `()`. A function whose result type is
`never` does not return normally. It can end only by trapping, by looping forever or by calling
another function that returns `never`.

**SYN-14.** A function body is a block. A `;` in place of the body declares a function without a
body. That is allowed only for a trait method that every implementation must provide and for a
function in an `extern` block. *Checked by the compiler.*

## 4. Statements

**SYN-15.** Blocks are statements and have no value. A function gives its result with `return`. If
a function's result type is neither `()` nor `never`, the end of its body must be unreachable.
*Checked by the compiler.* A tail expression without `;`, as in Rust, is a syntax error, and its
hint names `return`.

**SYN-16.** `let pattern: T = init;` binds the pattern's names immutably. The initialiser is
required and the pattern must be irrefutable (chapter 04). `var name: T = init;` binds one mutable
name. Its initialiser may be omitted, in which case the variable must be assigned before every
use (chapter 05). The type annotation may be omitted only if the initialiser alone determines the
type (chapter 04).

**SYN-17.** Assignment, `place = init;`, and compound assignment, `place += expr;`, are statements,
not expressions. A condition can therefore never be an assignment, and assignments cannot chain.
The left side must be a place (01 §6). *Place checked by the compiler.*

**SYN-18.** `if condition { ... }`, optionally followed by `else { ... }` or `else if ...`. The braces
are required and the condition has type `bool`. Parentheses around a condition parse as a
parenthesised expression and are removed by canonical form (CAN-8).

**SYN-19.** `match scrutinee { arms }` tests patterns in order. An arm is a pattern, an optional
guard `if condition`, `=>`, then either a block or an expression followed by `,`. A jump or an
assignment followed by `,`, as in `x => return y,` and `x => n = y,`, is short for a block with that
statement, and so is a `match` that gives no value. The `,` of the last arm may be missing, and one behind a block is allowed (CAN-8). The patterns must
together cover every value of the scrutinee's type (chapter 04). When `match` is a statement, an
expression arm must have type `()` or `never`. *Exhaustiveness and arm types checked by the
compiler.*

**SYN-20.** A `match` produces a value only in an initialiser position: as the initialiser of
`let` or `var`, as the right side of `=`, as the operand of `return`, or as an arm of a `match` that
gives a value itself: `0 => match b { .. }`. In such a value match,
each expression arm gives the value, and each block arm must not complete normally, for example
by ending in `return`, `fail`, `break`, `continue` or a call returning `never`. Anywhere else,
`match` is a statement. *Position checked by opspec, block arms by the compiler.*

Rationale: making blocks and `match` statements keeps one way to give a function its result,
`return`, and removes the Rust idiom in which one missing `;` changes a block's type. Allowing
`match` as an initialiser keeps its most common use as a value.

**SYN-21.** The loops are `for pattern in expr { }`, `while condition { }` and `loop { }`. A loop
can be labelled by writing `label name` before it. Label names are unique within a function
body. Loops have no value. *Uniqueness checked by the compiler.*

**SYN-22.** Jumps:

- `break;` and `break name;` leave the innermost loop or the labelled one.
- `continue;` and `continue name;` start its next iteration.
- `return;` and `return init;` leave the function.
- `fail expr;` leaves the function through its failure channel. It is allowed only in a function
  with a `fails` clause, and the expression must have the declared error type.

A labelled jump must name an enclosing loop. *Checked by the compiler.*

**SYN-23.** `defer { ... }` schedules the block to run when the enclosing block is left in any way
other than a trap. Deferred blocks run in reverse order of their `defer` statements. A deferred
block must not contain a jump that leaves it, nor `try`. *Checked by the compiler.* Chapter 07
gives the full semantics.

**SYN-24.** An unsafe block is `unsafe("justification") { ... }`, where the justification is a
string literal, which must not be empty (UNS-2). Chapter 11 defines what may happen inside one.

**SYN-25.** Inline assembly is a statement, `asm("line", "line", ..., operand, ...);`, and may appear
only inside an unsafe block. Its texts are the lines of the template. Its operands are
`in(reg) expr`, `out(reg) place`, `inout(reg) place`, `lateout(reg) place`, `in(sym) NAME` and
`options(word, ...)`. Chapter 11 gives their meaning. *Checked by the compiler.*

## 5. Expressions

**SYN-26.** The precedence of operators is a partial order. The table lists every combination
the grammar accepts without parentheses, from the tightest binding to the loosest. Any combination
not shown needs parentheses, and is a syntax error with a hint that shows them.

| Level | Operators | How operands may combine |
|---|---|---|
| 1 | postfix `.name`, `.0`, `(args)`, `[args]` | left to right, any number |
| 2 | prefix `-` `~` `*` `&` `&mut` `try` `await` | apply to a level-1 operand, nest freely |
| 3 | `*` `/` `%`, then `+` `-` | the usual arithmetic precedence, left-associative |
| 3 | `&` chain, `\|` chain, `^` chain | one operator per chain, operands at level 2 |
| 3 | `<<` `>>` | exactly two operands at level 2 |
| 4 | `==` `!=` `<` `<=` `>` `>=` `..` `..=` | at most one, between two arithmetic operands |
| 4 | `is` | an arithmetic operand on the left, a pattern on the right (SYN-47) |
| 5 | prefix `not` | one level-2 operand |
| 6 | `and` chain or `or` chain | one of the two per chain |
| 7 | `c ? a : b` | operands at level 6 |
| 8 | `orelse`, `catch` | at most one per expression |

Between level 2 and level 3 stands `x as T`, where `T` is the type of a number or `char`. It is short for
`T.from(x)` (CAN-8), which exists only if every value of `x` is one of `T` (TYP-44), so nothing is lost.

The three level-3 rows are alternatives: an operand uses one of them and never combines them.

**SYN-27.** Comparisons and ranges do not chain. `a < b < c` is an error, and its hint is
`a < b and b < c`.

**SYN-28.** `not` takes one operand at level 2: `not done`, `not list.is_empty()`, `not (a == b)`.
Writing `not a == b` is an error. *Checked by opspec.*

**SYN-29.** `and` and `or` do not mix without parentheses: write `(a and b) or c`.

**SYN-30.** A bitwise chain uses exactly one of `&`, `|` and `^`, and a shift has exactly two
operands. Neither mixes with arithmetic or with another bitwise operator, and neither is ever an
operand of a comparison or a range. Write `(a & b) == 0`, `(a << 2) + 1` and `x == (a & b)`.

Rationale for SYN-26 to SYN-30: every combination the grammar accepts means the same thing in C,
C++, Rust, Go, Java, Python and Swift. Each one it rejects is either read differently by two of
them or is one that compilers already warn about. C reads `a & b == c` as `a & (b == c)`, while
Rust reads it as `(a & b) == c`. Python reads `not a == b` as `not (a == b)`, while C++ reads it
as `(not a) == b`. GCC's `-Wparentheses` warns about the remaining cases: chained comparisons
like `x <= y <= z`, `&&` within `||`, `+` or `-` inside a shift, comparisons as operands of `&`,
and arithmetic as an operand of `|`. GCC's `-Wlogical-not-parentheses` warns about `!a == b`.
Opoka turns those warnings into grammar rules (P11). The cost is a pair of parentheses in code
that would have been ambiguous to someone.

**SYN-31.** The conditional operator `c ? a : b` evaluates `c` and then exactly one of `a` and `b`.
Its operands are level-6 expressions, so a nested conditional needs parentheses:
`x < 0 ? -1 : (x > 0 ? 1 : 0)`. `if` is a statement, and `?` is the only expression-level
choice.

**SYN-47.** `value is pattern` is `true` if the value matches the pattern, and `false` if not:
`token is Token.name(_)`, `c is 'a'..='z' | '0'..='9'`, `not (x is Option.none)`. It means the same as a
`match` whose arm for the pattern gives `true` and whose arm `_` gives `false`, so it only looks at the
value and takes nothing out of it. The pattern binds no names, and one that every value matches is an
error (TYP-50). `is` does not chain with comparisons (SYN-27), and `not` before it needs parentheses
(SYN-28).

Rationale: a test for one variant would otherwise need a function of five lines. Three of the four
agents of round 5 wrote such functions, or `matches!`, the macro of Rust for this. A name in the pattern
would be visible only sometimes, which `match` expresses better.

**SYN-32.** `orelse` and `catch` bind loosest, and an expression has at most one of them.

- `e orelse rhs` and `e orelse { block }` unwrap an `Option`.
- `e catch name => rhs` and `e catch name { block }` handle a failing call; `=>` before the block is allowed (CAN-8).
- `rhs` is `fail expr`, `return`, `return expr`, `break`, `continue` (each optionally labelled
  where that applies) or an expression at level 7.
- A handler block must not complete normally.

Chapter 07 gives the semantics.

**SYN-33.** `try` and `await` are prefix operators at level 2. `try e` propagates the failures of
the failing calls in `e`, and `await e` waits for a task. Chapters 07 and 08 give their meaning.
A Rust-style `?` suffix is a syntax error, and its hint names `try`.

**SYN-34.** An argument written `name: value` is named, and `name` must be a bare identifier. A
call's arguments are either all positional or all named. Named arguments appear in the declared
order of the parameters or fields they name. *Checked by the compiler. The grammar parses a named
argument as `expr ':' expr`, so the bare-name rule cannot be checked by the parser.*

Rationale: a named argument is checked against the declaration, so swapping two arguments of the
same type becomes an error instead of a silent bug.

**SYN-35.** A value of a struct or variant is constructed by a call. `Point(x: 1, y: 2)` names every
field, `Shape.circle(center: c, radius: 3)` names a variant's fields, and `ConfigError.parse(e)`
gives a positional payload. There are no struct literals with braces. A brace after a type
name is a syntax error, and its hint shows the call form.

**SYN-36.** Explicit generic arguments are written in brackets after the name, as in
`Vec[u8].new()` and `max[i32](a, b)`. The parser reads the brackets as an index expression.
Name resolution reads them as type or constant arguments when the name denotes a generic item.
This is the approach Go takes. Angle brackets in an expression are an error, and the hint shows
the bracket form. Since the brackets are read as an expression, a type in them that looks like none, such as `&dyn Shape`,
`fn(u32) -> u32` or `Grid[{N * 2}]`, needs a name first: `type Any = &dyn Shape;` and then `size_of[Any]()`.

**SYN-37.** A closure is written `fn [captures] (parameters) fails E effects [..] -> T { body }`. The
capture list names every variable from the enclosing scope that the body uses:

- `x` moves `x` into the closure, or copies it if its type is `Copy`.
- `&x` borrows `x` shared.
- `&mut x` borrows `x` exclusively.

A closure that captures nothing has no list. Inside the body, a variable captured as `&x`
or `&mut x` has the borrow's type, `&T` or `&mut T`. If the variable is itself a borrow, `&T` or
`&mut T`, the closure borrows what it leads to, as a call does that gets the variable as an argument
(MEM-15). Inside the body it is then again `&T` or `&mut T`, and not a borrow of a borrow. Using a
variable that is not listed is an error. In a method, `self` is captured in the same three ways. *Checked by the
compiler.* A closure that captures a borrow
is a ref type and cannot outlive the loan (MEM-25).

A parameter of a closure need not say that it is `static`. If whoever takes the closure gives it `static` values,
`fn (w: &str) -> bool { .. }` has a `& static str` there, and its body may rely on that. A closure whose result is
`static` can stand where a result that borrows is wanted, and one that takes any borrow where only `static` ones come.

**SYN-38.** An f-string interpolation holds any expression without braces, as in `{a + b}`, `{*x}` or
`{found ? "yes" : "no"}` (LEX-17).

**SYN-39.** A hole `todo("note")` or `todo()` may appear wherever an expression may. It has
whatever type its position requires. Chapter 12 gives its semantics.

## 6. Patterns

**SYN-40.** In a pattern, a bare identifier in lower case introduces a new binding. One in upper case
is written as only constants are (SYN-46), and names the constant: `MAX`. A dotted path, such as
`Option.none` or `limits.MAX`, names an enum variant or a constant. An identifier or path followed
by `(...)` names a struct or variant and matches its fields. A variant written without its enum,
such as `none` instead of `Option.none`, is therefore a binding that matches everything.
Because of that, the compiler reports an error when a bare identifier in an arm of a `match` has
the name of a variant of the enum there. The patterns of `let` and `for` do not choose, so there it
is always a binding. *Checked by the compiler.*

**SYN-41.** An or-pattern `p | q` matches if either alternative matches. Every alternative binds the
same names, with the same types. *Checked by the compiler.*

**SYN-42.** Literal patterns are integers (optionally negative), bytes such as `b'a'`, characters,
strings, `true` and `false`. A range pattern `a..b` or `a..=b` joins two literals of the same type with `a < b`, or
`a <= b` for the inclusive form. `_` matches anything and binds nothing. *Literal form checked by
opspec, types and order by the compiler.*

**SYN-43.** Sub-patterns:

- A positional payload is matched positionally: `ConfigError.parse(e)`.
- Named fields are matched by name. Write `field: pattern`, or just `field` to bind a variable
  of the same name.
- The listed fields appear in declaration order. A pattern that does not list every field ends
  with `..`, as in `Shape.circle(radius, ..)`.
- For a positional payload, `..` may end the list and stands for the remaining positions.

*Checked by the compiler.*

## 7. Types

**SYN-44.** These are the forms of type syntax. Chapter 04 gives their meaning.

| Form | Example |
|---|---|
| Named type, with optional arguments in brackets | `u32`, `Vec[u8]`, `Box[T, &Arena]`, `Self`, `Self.Item` |
| Shared and exclusive borrow | `&T`, `&mut T` |
| Borrow or view of static data | `static str`, `static &Config`, `static Span[u8]` |
| Trait object | `dyn Shape`, `dyn Read + Send` |
| Function and closure type | `fn(i32) -> i32`, `&fn(u8) effects [io]`, `extern "c" fn(i32) -> i32` |
| Tuple, with two or more elements, and unit | `(u8, u16)`, `()` |
| Array | `[u8; 16]`, `[[f32; C]; R]` |
| The empty type | `never` |

There is no syntax for raw pointers, optional types or slices. Those are the library types
`Ptr[T]` and `PtrMut[T]` (chapter 11), `Option[T]` and `Span[T]` (chapter 04).

**SYN-45.** An array length or a constant generic argument is an integer literal, the path of a
constant, or a braced compile-time expression, as in `[u8; {N * 2}]`. The number of times in `[x; n]`, which is a value, needs no
braces. *Form checked by opspec,
evaluation by the compiler (chapter 10).*

## 8. Names

**SYN-46.** Names follow fixed conventions, and a name that breaks them is an error:

| Kind | Convention | Examples |
|---|---|---|
| Types, traits, type parameters, effect parameters | UpperCamelCase: each word has one capital, its first letter | `Point`, `IoError`, `CStr`, `T`, `E` |
| Functions, methods, variables, parameters, fields, modules, enum variants, labels | lower_snake_case | `parse_u32`, `bad_digit`, `outer` |
| Constants, statics, constant generic parameters | UPPER_SNAKE_CASE | `MAX_LEN`, `N` |

A leading `_` marks a binding that is intentionally unused: `_scratch`. The primitive types
(`u8`, `bool`, `str`, ...) are lower case by definition. A foreign symbol whose name breaks
the convention is declared under a conforming name and linked with `@link_name("SDL_Init")`
(chapter 11). *Checked by the compiler.*

Rationale: with enforced conventions, the spelling of a name tells a reader and a model what
kind of entity it is before the name is resolved. A whole class of plausible variants, such as
`HTTPServer`, `HttpServer` and `Http_Server`, is reduced to one (P2).

## 9. Canonical form

OP-Text has exactly one canonical layout. `opc fmt` will produce it, and every tool that emits
OP-Text emits it. The canonical form is computed from the syntax tree, comments included, so
two programs with the same tree have the same text. That is what lets the tree and the text
projections round-trip (P1, P2).

**CAN-1.** The canonical form of a program is unique and is a fixed point of formatting.
Formatting changes only whitespace, line breaks, trailing commas, redundant parentheses and
brackets, and the blocks of jumps (CAN-8), the order of `use` items (CAN-10), the spelling of numeric literals (CAN-12),
the order of effect names and the default clause `effects [trap]` (EFF-4), a word `ref` that says
nothing (CAN-10), and the spacing and place of comments (CAN-11). It never changes the sequence of
the other tokens.

**CAN-2.** Indentation is four spaces per level, with no tabs. Lines have no trailing whitespace
and end with LF. A file ends with exactly one LF.

**CAN-3.** Items are separated by exactly one blank line, and `use` items form one group with no
blank lines inside it. Statements, members and the elements of other lists may be separated by at
most one blank line, and the tree records where (REP-3). A blank line inside a list breaks the list
(CAN-6). There is no blank line directly after `{` or directly before `}`.

**CAN-4.** An opening brace ends the line of the construct it opens and is preceded by one space.
A closing brace is on its own line, indented like the line that opened the construct. An empty
block is written as `{`, a line break and `}`. The one exception is a function with contracts,
whose opening brace is on its own line (CAN-9).

**CAN-5.** Spacing:

- One space goes around binary operators, `=`, compound assignments, `=>`, `->`, and the `?` and
  `:` of the conditional operator. The range operators `..` and `..=` take no spaces: `0..n`.
- One space goes after `,` and after the `:` of an annotation or a named argument. No space goes
  before `,`, `:` or `;`.
- No space goes inside `()` or `[]`, or before a postfix `(`, `[` or `.`.
- No space goes after a prefix operator. The keyword operators `not`, `try` and `await` are
  followed by one space. A borrow of a borrow and a negated operand keep one space:
  `& &x`, `a - -b` (LEX-18).
- No space goes between `@` and an attribute name.
- A closure has one space after `fn` and one after its capture list: `fn (x: i32)`,
  `fn [a, &mut b] ()`. A function's name, a function type's `fn` and a callee are followed
  directly by `(`.

**CAN-6.** A line is at most 100 columns wide, unless nothing on it can be broken. A construct that
does not fit is broken at its outermost list: each element goes on its own line, indented one
level, and the closing delimiter goes on its own line. Lists are decided from left to right: each
stays on one line if the line fits up to the next place where it could break. The clauses after
a parameter list count as part of that list, so a signature breaks at its parameters (CAN-9).
A call whose last argument is a closure, or a borrowed closure, keeps it on the line of the call's
`(` when everything up to the closure's opening brace fits there, and only the closure's body is
broken, as in [concurrency.op](examples/concurrency.op). Otherwise the arguments are broken like
any list.
A list that holds a comment is broken.

**CAN-7.** A trailing comma is written exactly when a list is broken over several lines.

**CAN-8.** Parentheses that the grammar does not require are removed: `if (x) {` becomes `if x {`,
and `return (a * b) + c;` becomes `return a * b + c;`. A dependence clause with one name has no
brackets: `in [a]` becomes `in a`. A jump or an assignment that is the arm of a `match` gets its block, and so does a `match` that gives no
value: `x => return y,` becomes `x => { return y; }`, on three lines. An arm that is an expression ends with
`,`, and one that is a block or a `match` does not. The `=>` between a handler's name and its block is removed.
`x as u64` becomes `u64.from(x)`.

**CAN-9.** A function signature that fits on one line stays on one line. Otherwise the parameters are
broken one per line (CAN-6). Each `requires` and `ensures` clause, and a `safety` clause that does
not fit on the signature's line, goes on its own line indented one level. When a clause is on its
own line, the opening brace of the body goes on its own line at the function's indentation, as in
[contracts.op](examples/contracts.op), and a function without a body ends its last clause with
`;`. The `safety` clause of a trait is laid out the same way.

**CAN-10.** `use` items come first, sorted by path, comparing segments by their characters, then by
alias. All other items, and the members of traits and impls, stay in source order. Attributes
come one per line, in source order, after the item's doc comment and before the item. A generic
parameter's modifiers are written `ref` before `linear`, and `ref` is omitted for a parameter of a
function that takes callables, which takes ref types anyway (TYP-30).

**CAN-11.** A comment is attached to the syntax node that follows it, to the end of the line it
ends, or to the end of the block it closes (REP-3), and is written there. A comment inside an
expression is written before the statement or declaration that holds it. Line comments have one
space after `//`, `///` or `//!`, unless they are empty or the marker is followed by another `/`,
and no trailing whitespace.

**CAN-12.** Hexadecimal digits are lower case (`0xff`). Digit separators are kept as written. An
exponent is written with a lower-case `e` and no `+` sign: `1.0e5`, `2.5e-3`. String, byte and
character literals are kept as written.

## 10. Foreign idioms

*Informative.* Models write Opoka after seeing far more of other languages (docs/RESEARCH.md F1,
F7). The table lists the look-alikes that the lexer and parser reject, with the hint
each produces. The invalid example for each is in [examples/invalid/](examples/invalid/). Idioms
marked *compiler* are caught by name resolution or type checking, and their hints are a requirement
for the Phase 4 compiler.

| Written | From | Opoka | Caught by |
|---|---|---|---|
| `a && b`, `a \|\| b`, `!a` | C, Rust | `a and b`, `a or b`, `not a` | LEX-18 |
| `std::io`, `#[test]`, `/* .. */` | Rust, C | `std.io`, `@test`, `//` | LEX-18 |
| `x++`, `x--` | C | `x += 1`, `x -= 1` | LEX-18 |
| `&'a T` | Rust | `-> &T in items` | LEX-13 |
| `parse(x)?` | Rust | `try parse(x)` | SYN-33 |
| `a < b < c` | Python | `a < b and b < c` | SYN-27 |
| `a & b == c` | C, Rust | `(a & b) == c` | SYN-30 |
| `not a == b` | Python | `not (a == b)`, `a != b` | SYN-28 |
| `a and b or c` | C, Python | `(a and b) or c` | SYN-29 |
| `Point { x: 1, y: 2 }` | Rust, Go | `Point(x: 1, y: 2)` | SYN-35 |
| `Vec<u8>`, `fn f<T>()`, `max<i32>(a, b)` | Rust, C++ | `Vec[u8]`, `fn f[T]()`, `max[i32](a, b)` | SYN-36, SYN-44 |
| `x as u8` for a larger `x` | Rust, C | `u8.try_from(x)`, `u8.truncate(x)`, `u8.saturate(x)` | TYP-44 |
| `let mut x = 0;` | Rust | `var x: i64 = 0;` | SYN-16 |
| `if let Some(x) = o` | Rust | `match`, or `let x = o orelse ...;` | SYN-18 |
| `matches!(x, P)` | Rust | `x is P` | LEX-18, SYN-47 |
| `x is not P` | Python | `not (x is P)` | SYN-47 |
| `pub(crate)` | Rust | `internal` | SYN-5 |
| `where T: Ord` | Rust | `fn f[T: Ord]` | SYN-9 |
| `\|v\| v + 1` | Rust | `fn (v: i32) -> i32 { return v + 1; }` | SYN-37 |
| `a + b` as the last line of a body | Rust | `return a + b;` | SYN-15 |
| `def f():`, `elif` | Python | `fn f()`, `else if` | SYN-3, SYN-18 |
| `for (i = 0; i < n; i++)` | C | `for i in 0..n` | SYN-21 |
| `struct S { .. };` | C, C++ | no `;` after a brace | SYN-3 |
| `1.`, `.5` | C, Python | `1.0`, `0.5` | LEX-11 |
| `unsafe { .. }`, `unsafe impl` | Rust | `unsafe("reason") { .. }`, `unsafe("reason") impl` | SYN-24, UNS-9 |
| `unsafe extern "C" { .. }` | Rust | `extern "c" { .. }` | FFI-4 |
| `let x = if c { a } else { b };` | Rust | `let x: T = c ? a : b;` | SYN-31 |
| `let x = { .. };`, `f(unsafe { .. })` | Rust | a `var` before the block, assigned inside it | SYN-15 |
| `let x: T;`, `x: T = 5;`, `int x = 5;` | Rust, Python, C | `var x: T;`, `let x: T = 5;` | SYN-16 |
| `let Some(x) = o else { .. };` | Rust | `let x: T = o orelse return;` | SYN-32 |
| `task.await` | Rust | `await task` | SYN-33 |
| `&[T]`, `&mut [T]`, `x: impl Shape` | Rust | `Span[T]`, `SpanMut[T]`, `fn f[T: Shape](x: T)` | SYN-44 |
| `use a.{b, c};`, `use a.*;`, `import a` | Rust, Python, Java | one `use` for each item | SYN-6 |
| `struct S(T);`, `struct S;`, `x: T;` and `x: T = 0` as fields | Rust, C | named fields with `,` and without defaults | SYN-7 |
| `circle { r: f32 }`, `low = 1` in an enum | Rust, C | `circle(r: f32)`, `@discriminant(1)` | SYN-7 |
| `static mut X`, `const` in a function, `let` outside one | Rust | `static var X`, `let`, `const` or `static` | SYN-8 |
| `fn f(x: T): R`, `-> R effects [..]` | TypeScript, Kotlin | `fn f(x: T) effects [..] -> R` | SYN-9 |
| `fn f(mut x: T)` | Rust | copy it: `var y: T = x;` | SYN-12 |
| `self: &mut Self` | Rust, Python | `&mut self` | SYN-12 |
| `_ = f();` | Zig, Go, Swift | `let _ = f();` | ERR-9 |
| `paint(.red)` | Swift, Zig | `paint(Color.red)` | TYP-16 |
| `if x:` and an indented body | Python | `if x { .. }` | SYN-15 |
| `if x = 5` | C | `if x == 5` | SYN-17 |
| `0 => f();` as an arm | C, Java | `0 => f(),` | SYN-19 |
| `throw e;`, `raise e;` | C++, Python | `fail e;` | SYN-22 |
| `new P(1)`, `p->x`, `a[..3]` | C++, Java, Rust | `P(x: 1)`, `p.x`, `a[0..3]` | SYN-35, SYN-1 |
| `class`, `interface`, `async fn`, `mod m;` | many | `struct`, `trait`, `effects [suspend]`, one file for each module | SYN-3, EFF-1, MOD-4 |
| `'text'`, `# text` | Python | `"text"`, `// text` | LEX-13, LEX-18 |
| `match` as an operand | Rust | bind it with `let` first, or `x is P` for a test | SYN-20 |
| `null`, `None`, `nullptr` | C, Python | `Option.none` | MOD-8 |
| `"a" + "b"` | Python, Java | `String.format(f"{a}{b}")` | compiler |
| `bytes[i] == '('` | C | `bytes[i] == b'('` | compiler |
| `text.split(",")` | Python, Java | `text.split(',')`, a `char` | compiler |

## 11. Checking a prefix

*Informative.* The LL(1) parser computes the exact set of tokens that may come next, at any point
in a program. `opspec.py next FILE` treats a file as an unfinished program, reports whether it is
a valid prefix, and lists what may follow. For
[examples/prefix/bitwise-chain.op](examples/prefix/bitwise-chain.op), which ends in
`return a & 3`, it reports:

```
valid prefix; may continue with: '&', '(', '.', ';', '?', '[', 'and', 'catch', 'or' or 'orelse'
```

After `a & 3`, the only operator that may continue is `&`. The operators `|`, `+` and `<<` are
not in the set, and neither are the comparisons. The partial order of SYN-26 is enforced while
the code is being written, not after it is finished. Each file in
[examples/prefix/](examples/prefix/) states the expected set on its first line, and
`opspec.py check` verifies it.

The same computation produces the expected set in every syntax error. It is the primitive a
grammar-constrained decoder needs. Making type errors detectable on prefixes as well is a
goal for the AI Interaction Protocol (Phase 3) and the compiler (Phase 4) (P5).
