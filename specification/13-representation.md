# 13. Program representation

*Draft 0.1. Normative.*

An Opoka program has one semantic model, **OP-Tree**, and several lossless projections of it
(P1, TD-002). This chapter defines the tree, the addresses of its parts, its JSON and binary
encodings, its hashes and the edits that change it. The node kinds are defined in
[representation/kinds.txt](representation/kinds.txt), which `opspec.py check` validates and the
compiler's code is generated from (TD-033).

| Projection | What it is for |
|---|---|
| OP-Text | The canonical source text (chapters 02 and 03). Models read and write it, and Git stores it. |
| OP-Tree | The tree in the compiler and in every tool |
| OP-JSON | A JSON encoding for tools that are not models: indexers, analysers, CI |
| OP-Bin | A binary encoding for caches, packages and hashing |
| Diagnostic view | Text for people and models, with source excerpts and repair edits (chapter 14) |

The compiler's intermediate representations (HIR, MIR, LIR) are internal and are specified with
the compiler (ARCHITECTURE §4).

## 1. OP-Tree

**REP-1.** An OP-Tree is a tree of **nodes**. Each node has a **kind** from the closed set in
`kinds.txt`, and the fields its kind declares, in the declared order. A field holds one of:

- a node, a list of nodes or an absent value, when the field is optional;
- an identifier;
- a lexeme, which is the canonical text of a literal or string token;
- a flag;
- one word from a fixed set, such as an operator name.

A field whose type is a **category**, such as `@expr`, holds a node of any kind in the category.

**REP-2.** The kinds of a language version are fixed. A later version may add kinds and add optional
fields at the end of a kind. It never removes or renumbers either. A kind's number is its position
among the kind lines of `kinds.txt`, counting from 1.

**REP-3.** Comments and blank lines are part of the tree, so printing loses nothing. They are
carried by the **attachable** kinds, marked `+` in `kinds.txt`: the module, items, members,
fields, variants, payload fields, parameters, statements, blocks, match arms and call arguments.
Each comment is placed by the first of these rules that applies:

1. A `//!` comment before the first item belongs to the module.
2. A comment on the line where an attachable node ends, with only `,` and `;` between them, is
   the **trailing** comment of the outermost such node.
3. A comment **leads** the outermost attachable node that starts at the next token.
4. A comment before the closing brace of a block, a `match`, or the body of a struct, enum, union,
   trait, impl or `extern` block is an **end** comment of that node. A comment after the last
   token is an end comment of the module.
5. Any other comment leads the innermost attachable node that contains it. A comment inside an
   expression therefore moves in front of the statement or declaration that holds it.

An attachable element of a list, other than an item of the module, records whether a blank line
precedes it: an empty line between the previous element and the element's first comment or
token. Items are always separated by one blank line (CAN-3). Comment text is normalised as CAN-11
says. A comment inside an error node is part of its raw text (REP-7). A `///` comment that these
rules do not put in front of a declaration documents nothing, which is an error (LEX-5).

The printer writes each comment where the same rule finds it again, so these rules hold for
printed text as they do for written text (REP-19).

**REP-4.** Spans, the source positions of nodes, are kept beside the tree and are not part of it.
Reformatting changes spans but never a tree or a hash.

**REP-5.** The tree has no parenthesis nodes. Grouping is implied by the tree's shape, and the
printer writes exactly the parentheses the grammar requires (CAN-8).

**REP-6.** Trees are canonical:

- Lexemes are stored in canonical form (CAN-12): hexadecimal digits in lower case, and exponents
  with a lower-case `e` and no `+`.
- `use` items come first in a module, sorted by path, as CAN-10 requires.
- Effect lists are in canonical order, and the default clause `effects [trap]` is absent except
  on a closure (EFF-4).
- A type parameter of a function that takes callables has no flag `ref` (CAN-10).

A tree is **canonical** when printing it and parsing the text gives the same tree. Parsing
produces canonical trees directly, and decoders reject trees that are not canonical (REP-14).
Every law in §7 is about canonical trees.

**REP-7.** A module that does not parse completely still has a tree. Each item that fails to parse,
and each member of an `impl`, a `trait` or an `extern` block that does, is replaced by an `error` node
that holds its raw text. The declarations around it keep their nodes, addresses and hashes, so tools
can work with the rest of the module. Error nodes are never encoded in OP-Bin and never hashed.

**REP-20.** A tree is at most 256 nodes deep, counting its root, and brackets nest at most 256 deep
in a text, counting `(`, `[`, `{` and the `{` of an f-string interpolation. Text that exceeds
either limit does not parse, and decoders reject deeper trees (REP-14), so no tool needs
unbounded recursion. A long chain counts too: `a + b + c` is a tree three nodes deep, since its
operators associate to the left. Printing never runs into the second limit, because no node writes
two brackets around its children, so the brackets of a printed tree nest no deeper than the
tree. *Checked by opspec for brackets and by the compiler.*

## 2. Addresses

**REP-8.** A **DeclPath** names a declaration. It is a sequence of segments separated by `.`:

| Declaration | DeclPath |
|---|---|
| An item | the module path, then the item name: `geometry.area` |
| An inherent impl block, and one of its members | `geometry.Square.impl`, `geometry.Square.new` |
| An inherent impl block whose parameters have bounds or modifiers | `sets.Bag[T].impl[T: Eq]`; its members are `sets.Bag[T].contains` |
| A trait impl block, and one of its members | `geometry.Square.Shape`, `geometry.Square.Shape.area` |
| An impl for a type with arguments | the canonical type text: `fmt.Vec[u8].Format` |
| A trait member | `geometry.Shape.area` |
| A `use` item | `geometry.use.Vec`, after the name it brings into scope |
| An `extern` block member | like an item: `hardware.write` |
| An `extern` block | `hardware.extern.0`, by its position among the module's extern blocks |
| An item that did not parse | `geometry.error.0`, by its position among them (REP-7) |
| A member that did not parse | `geometry.Square.error.0`, by its position in its block |

Methods are lower_snake_case and traits UpperCamelCase (SYN-46). A segment after a type
therefore names a member if it starts in lower case and a trait otherwise. `impl`, `use` and
`extern` are keywords, so they cannot collide with names. A number cannot start a name, so
`error.0` cannot either.

**REP-9.** A module may contain at most one inherent impl for each type and set of bounds, and at
most one impl for each pair of trait and type. Every impl therefore has a unique DeclPath. *Checked by
the compiler.*

A generic type can have several inherent impls, because some of its methods need more from its
parameters than others: `impl[T] Bag[T]` holds what every bag has, and `impl[T: Eq] Bag[T]` what a bag
of comparable values has.

**REP-10.** A **NodePath** addresses a node inside a declaration. It is a sequence of steps from the
declaration's node, separated by `/`. Each step is a field name from `kinds.txt`, followed by
`[i]` when the field is a list: `body/stmts[3]/expr/args[0]`. A NodePath does not mention kinds,
and the fields alone determine the node.

## 3. OP-JSON

**REP-11.** An OP-JSON document is a JSON object with the members `format`, `version`, `language` and
`root`. `format` is `"op-json"`, `version` is 1, and `language` is `"0.1"`.

- A node is an object whose first member is `"kind"`. Its fields follow, in `kinds.txt` order.
- An absent optional field is omitted. Every other field is present: lists, even when empty,
  and flags, as `true` or `false`.
- Identifiers, lexemes and words are JSON strings.
- Trivia follows the fields: `"leading"` (a list of comment lines), `"trailing"` (one comment),
  `"end"` (a list of comment lines) and `"blank_before": true`. Each appears only when not empty.

**REP-12.** Canonical OP-JSON text has no whitespace between tokens. In strings, `"` and `\` are
escaped, LF, CR and tab are written `\n`, `\r` and `\t`, other characters below U+0020 are
written `\u00XX`, and all other characters are written as UTF-8. The canonical text of a tree is
unique. [representation/op-json.schema.json](representation/op-json.schema.json) is the JSON
Schema, generated from `kinds.txt`.

## 4. OP-Bin

**REP-13.** An OP-Bin file starts with the four bytes `41 58 42 00` (`"OPB"` and NUL). Then come the
format version as a 16-bit little-endian integer, which is 1, and the language version as a
string. Then comes the root node. Numbers are unsigned LEB128 varints, and a string is its byte
length followed by its UTF-8 bytes.

A node is its kind number, then each field in `kinds.txt` order:

| Field type | Encoding |
|---|---|
| node | the node |
| list | the count, then each element |
| optional | one byte, 0 if absent or 1 if present, then the value |
| identifier, lexeme | a string |
| flag | one byte, 0 or 1 |
| word from a set | the word's position in the set, from 0 |

After an attachable node's fields come its trivia: the leading comments as a list of strings,
the trailing comment as an optional string, the end comments as a list of strings, and the
blank-line flag. There is no padding and no pointer, and each tree has exactly one encoding.

**REP-14.** A decoder rejects any input that does not follow REP-13: a wrong magic number or version,
an unknown kind, a truncated value, a word index out of range, or bytes left over after the root
node. It reports the byte offset of the problem and never crashes. OP-JSON decoders behave the
same way.

## 5. Hashes

**REP-15.** The **semantic encoding** of a declaration is its OP-Bin encoding without the header and
without trivia. Its **body hash** is the BLAKE3-256 hash of its semantic encoding. Its **interface
hash** is the BLAKE3-256 hash of the semantic encoding of its interface form. The interface form
is the declaration with these parts removed:

- the bodies of functions;
- the values of statics;
- the bodies of members, for impls and traits.

Contracts and the values of constants stay, because callers and compile-time evaluation depend on
them. A change that leaves the interface hash unchanged requires no dependent to be checked again
(TD-018).

## 6. Edits

**REP-16.** An edit changes a module's tree by address:

| Operation | Target | New text |
|---|---|---|
| `replace-decl` | a DeclPath | one declaration, which may have another name or kind |
| `insert-decl` | `before` or `after` a DeclPath, or the `end` of a module or of an `impl`, `trait` or `extern` block | one or more declarations |
| `delete-decl` | a DeclPath | none |
| `replace-node` | a DeclPath and a NodePath | text of the node's category: an expression, statement, type, pattern or block |
| `fill-hole` | a DeclPath and the NodePath of a `todo` node | an expression |

New text is parsed from the grammar rule of its category, starting the LL(1) parser at that rule.
So every fragment is checked as it is parsed, with the same diagnostics as a whole file.

The NodePath of `replace-node` names a place, which may be empty. An optional field that is absent,
such as `ret` or `body/stmts[0]/else`, is filled by writing it. The index after the last element of a
list appends to it. The text for an element of a list may have any number of elements, so an empty
text removes one and a longer one adds more.

**REP-17.** An **edit batch** is applied atomically, to one module or several. Every address in it
refers to the modules as they were before the batch, so the author of a batch does not have to work
out how one edit moves what the next one addresses. Two edits that touch the same place contradict
each other.

The batch fails, and nothing changes, if a target does not exist, if edits overlap, if a text does not
parse, or if a changed module would not parse or would have two declarations with one DeclPath. Every
edit that cannot be applied is reported, not only the first. The result of a successful batch is
printed in canonical form. Comments that were attached to replaced nodes, and are not in the new text,
are reported.

**REP-18.** When a model writes edits, the code travels in a plain-text **envelope**, never inside a
JSON string, because escaping makes models write worse code (docs/RESEARCH.md §5.2, §5.6):

```
@@ replace-decl geometry.area
pub fn area(shape: &Shape) -> u64 {
    return 0;
}
@@ end
```

Each edit is a header line, then its text, then the line `@@ end`. The header is `@@`, the operation
and the target. `insert-decl` has the place in front of the target, as in
`@@ insert-decl after geometry.area`, and `replace-node` and `fill-hole` have the NodePath after it, as
in `@@ replace-node geometry.area body/stmts[0]/value`. A `delete-decl` has no text, and its `@@ end`
may be left out. Between edits, empty lines and the fences of a Markdown code block are ignored. Any
other text there is an error, because it may be part of an edit whose header is missing. A line
starting with `@@` can never be Opoka source, because `@@` is a syntax error, so the delimiter cannot
clash with code.

## 7. Laws

**REP-19.** For every canonical tree `t`, and every text `x` that parses without error nodes:

```
parse(x) is canonical                   parsing canonicalises
parse(print(t)) == t                    printing loses nothing
print(parse(print(t))) == print(t)      canonical text is a fixed point (CAN-1)
json_decode(json_encode(t)) == t        bin_decode(bin_encode(t)) == t
hash(t) == hash(parse(print(t)))
```

If a text `y` differs from `x` only in layout, that is in whitespace, line breaks, trailing commas
and redundant parentheses, then `parse(x)` and `parse(y)` are equal apart from comments and blank
lines. The laws are not promised for modules with error nodes, whose raw text keeps its own
layout. *Checked by the compiler's tests: on every example in the specification, on copies of the
examples with their layout changed, and on generated trees and comments.*
