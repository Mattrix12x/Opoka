# 14. The AI Interaction Protocol

This chapter defines how a tool that writes programs talks to a compiler. The tool may be a language
model with a small program around it, an editor, or a script. The compiler answers questions about a
program, checks it before it is complete, and applies changes to parts of it.

The protocol names no model and no vendor. A client needs a way to start a process and to read and
write JSON.

## 1. Messages

**PRO-1.** Messages are JSON-RPC 2.0, as UTF-8 text, one message per line. A line is at most 64 MiB
long. The server reads requests from one stream and writes responses to another, normally its
standard input and output. It answers requests in the order in which they arrive. There are no
batches: a client writes one request per line. An empty line is ignored.

**PRO-2.** The method `describe` returns the version of the protocol, the version of the language,
what the server checks (PRO-12), and every method with a summary and a JSON Schema of its parameters.
A client that has never seen the protocol can learn it from this one call. This chapter defines
version `0.1`. Within a version, methods, optional parameters and members of results may be added,
so a client ignores members that it does not know.

**PRO-3.** `params` is an object: parameters are passed by name. A parameter that the method does not
have is an error, because a misspelled option that is silently ignored would change what the answer
means. A request without an `id` is a notification: it is carried out and gets no response, not even
for an error.

**PRO-4.** An error response has one of these codes. Its `message` says what is wrong in one sentence,
and names what would have been right where that is known.

| Code | Meaning | `data` |
|---|---|---|
| -32700 | the line is not JSON, or not UTF-8 | |
| -32600 | the JSON is not a request | |
| -32601 | there is no such method | |
| -32602 | a parameter is missing, unknown or has the wrong type | |
| -32001 | a module, declaration, node or diagnostic does not exist | |
| -32002 | the text or the edits have errors, and nothing was changed | `diagnostics`, `refused` or `line` (PRO-15) |

A program with mistakes is not an error of the request. `open` and `check` report them in a normal
result.

## 2. The workspace

**PRO-5.** The server keeps a workspace: a set of modules, each with its path and its text, which the
client opens, changes and closes. It lives in the server's memory. The server reads and writes no
files, uses no network and starts no programs, so a client decides what is stored and where. A
module may have errors; its declarations without errors can still be read, addressed and edited.

**PRO-6.** The same requests in the same order give the same responses, byte for byte. A result does
not depend on time, on the machine or on earlier sessions.

**PRO-7.** Places in a program are given in two ways:

- **Positions** are for people and editors. A `span` has the byte offsets `start` and `end` in the
  module's text, and the `line` and `col` of its start. Lines and columns count from 1, and columns
  count characters.
- **Addresses** are for edits. A DeclPath (REP-8) names a declaration, and a NodePath (REP-10) a node
  in it. An address stays valid when text before it changes.

## 3. Diagnostics

**PRO-8.** A diagnostic is an object with these members. Members that do not apply are absent.

| Member | Value |
|---|---|
| `code` | the rule that is broken, such as `SYN-16` (PRO-9) |
| `category` | the kind of rule: `lexical`, `syntax`, `form`, `types`, `ownership`, `effects`, `failures`, `concurrency`, `modules`, `compile_time`, `unsafe`, `contracts`, `holes`, `representation`, `lint` or `limit` |
| `severity` | `error` or `warning` |
| `message` | one sentence that says what is wrong |
| `module`, `span` | where (PRO-7) |
| `file` | the file of the module, if the server read it from one |
| `decl`, `node` | the DeclPath of the declaration, and the NodePath in it |
| `found`, `expected` | for a syntax error, the token and the list of what could stand there |
| `hint` | what to write instead, where the mistake is recognised (chapter 03 §10) |
| `fixes` | repairs that have been tried (PRO-10) |
| `explanation`, `context` | with `"explain": true`, what is needed to understand it without reading more (PRO-24) |

An error that comes from an unclosed bracket names the declaration that has the bracket, although
the parser notices it later.

**PRO-9.** The code of a diagnostic is the rule of this specification that the program breaks. The
method `explain` returns the text of that rule with programs that break it. There is no second
numbering to learn, and a model that has read the specification knows the codes. The one other code is
`LIMIT`: the program is right as far as this specification goes, and uses something that this
implementation cannot do yet. It is an error, never a warning, because nothing is ignored silently.

**PRO-10.** A fix has a `title`, a `grade` and a list `replace` of replacements, each with `start`,
`end` and `text`, in order and without overlaps. The server offers a fix only after trying it: with
the fix, reading gets past the error. A fix for a type error follows from the types on both sides instead,
and `fix` takes it back if the problem is still there. At most three are offered, the likeliest first.

- The grade `auto` means that the text can mean nothing else in Opoka. `&&` between two operands can
  only be `and`, and `a & b == c` can only be `(a & b) == c`, because `bool` has no bitwise
  operators. A client may apply such a fix without asking anyone.
- The grade `review` means that the fix is plausible. Someone who knows what the program is for,
  a person or a model, decides.

**PRO-11.** With `"as": "text"`, diagnostics are returned as compact text for a model to read: the
place and the message, the declaration, the line of the program, the hint, and each fix with the
lines as they would read after it. It holds nothing that the objects do not.

```text
geometry:2:14: error LEX-18: unexpected '&&': Opoka writes logical and as `and`
in: geometry.error.0
2|     return a && true
fix (auto): write `and`
2|     return a and true
```

**PRO-12.** The result of a check names what was `checked` and what was `unchecked`. "No errors" says
nothing about what is listed as unchecked. A complete compiler checks everything; until then, a
client that reports success also reports what was left out.

The checks are named `syntax` (chapters 02 and 03), `form` (rules that a declaration's own text
decides, such as a `break` outside a loop), `names` (what names and imports refer to, chapter 09),
`types` (chapter 04, with the types of contracts and unsafe operations), `effects` (chapters 06 and 07),
`ownership` (chapter 05) and `constants` (the values of constants and statics, chapter 10). A check of a
module looks at the declarations of the open modules and of the library, and a module that is imported
and not open is an error.

**PRO-23.** `lint` reports remarks: what no rule forbids and most likely was not meant. Their codes start with `LNT-`,
their severity is `warning`, or `error` if the package says so, and `explain` knows them like rules. A remark never
makes `check` fail. If the program has errors, `lint` reports those and nothing else.

**PRO-24.** With `"explain": true`, `check` and `lint` add to each diagnostic the text of its rule as `explanation`, and a
`context` with these members:

- `lines`: the lines around it, each with its number;
- `declaration`: the declaration that it is in, without its body;
- `uses`: the declarations of open modules that this one uses, each without its body, by its address;
- `imports`: what it uses from modules that are not open, such as those of the library.

## 4. Changing a program

**PRO-13.** `apply_edits` takes a batch of edits (REP-16), either as `envelope`, the plain text of
REP-18, or as `edits`, a list of objects with the members `op`, `at`, `target`, `node` and `text`. All
are applied or none is. Every address refers to the modules as they are before the batch (REP-17).
The result has:

| Member | Value |
|---|---|
| `applied` | `false` for a `dry_run`, which changes nothing |
| `modules` | each changed module with its new text, in canonical form |
| `changed` | each declaration that is new or different, with `added`, `removed`, `interface` or `body` |
| `recheck` | the declarations outside the batch that use one whose interface changed or that is gone |
| `lost_comments` | comments that were attached to replaced code and are gone |
| `diagnostics` | the problems that the changed modules have now |

A batch may leave problems, such as a call of a function that the next batch adds. It may not break
the structure that addresses rely on (PRO-15).

**PRO-14.** `fix` applies a fix that a diagnostic offers. Without `diagnostic`, it applies every fix
graded `auto`, and those that come up after them, until none is left. It works on text that does not
parse, where an edit has no node to address. The result has the new `text`, what was `applied`, and the
`diagnostics` that are left.

**PRO-15.** A batch that cannot be applied changes nothing, and its error (code -32002) has in `data`:

- `line`, if the envelope itself is malformed;
- `refused`, a list of the edits that cannot be applied, each with its index `edit`, its `header`,
  a `message`, and a `diagnostic` if its new text has an error;
- `diagnostics` and `text`, if each edit fits but a module would no longer parse, or two of its
  declarations would have one address.

All refusals are reported at once, so one more attempt can correct them all.

## 5. Methods

**PRO-16.** These are the methods. A parameter marked `?` may be left out.

| Method | Parameters | Result |
|---|---|---|
| `describe` | | versions, checks and methods (PRO-2) |
| `open` | `module`, `text` | adds or replaces a module, and checks it |
| `close` | `module` | removes a module |
| `check` | `module?`, `as?`, `explain?` | the diagnostics of one module or of all (PRO-8, PRO-12) |
| `lint` | `module?`, `as?`, `explain?` | remarks on a program without errors (PRO-23) |
| `fix` | `module`, `diagnostic?`, `fix?`, `dry_run?` | the repaired text (PRO-14) |
| `check_prefix` | `text`, `phrase?` | whether the text can go on, and with which tokens (PRO-17) |
| `format` | `text` | the canonical text (CAN rules) |
| `outline` | `module`, `hashes?` | each declaration with its address, kind, visibility and line |
| `signature` | `of` | a declaration or module without its bodies: what its users rely on |
| `show` | `decl`, `node?`, `as?` | the text of a declaration or node, or its tree as OP-JSON |
| `nodes` | `decl`, `as?` | the parts of a declaration that edits usually replace, with their NodePaths |
| `node_at` | `module`, `line`, `col` | the address of what is at a position |
| `holes` | `module?` | every `todo(..)` with its address, its note and what HOL-2 lists |
| `dependencies` | `decl` | what a declaration uses |
| `dependents` | `decl` | what uses a declaration |
| `type_of` | `decl`, `node` | the type of an expression or a variable (PRO-21) |
| `run` | `module?`, `input?`, `steps?`, `order?` | what `main` writes and how it ends (PRO-20) |
| `test` | `module?`, `decl?`, `steps?`, `order?`, `orders?` | the same for each test (PRO-20, PRO-22) |
| `apply_edits` | `envelope?`, `edits?`, `dry_run?` | the changed modules (PRO-13) |
| `guide` | `topic?` | a guide of a few pages, enough to write programs without having seen the language; about the topic `c`, how to work with libraries in C, and about `targets`, with other machines; about `library`, the modules of the library; and about the path of one of them, such as `core.date`, its public declarations |
| `grammar` | `form?` | the grammar, as EBNF or in the notation of the Lark parser |
| `explain` | `code` | the rule behind a diagnostic (PRO-9) |

**PRO-17.** `check_prefix` answers for an unfinished text: `valid`, whether it can be the start of a
`phrase`; `complete`, whether it could also end here; and `next`, what may follow, with the names of
all possible `tokens`. A phrase is a `file`, which is the default, or an `item`, `impl_member`,
`trait_member`, `stmt`, `block`, `expr`, `type` or `pattern`. Because the grammar is LL(1), the answer
is exact and costs one pass over the text. A generator can use it to rule out tokens that would lead
nowhere.

**PRO-18.** `dependencies` follows names, in the order of MOD-8, through every open module:

- `declarations` are those that the declaration names;
- `external` are paths into modules that are not open;
- `unresolved` are names that lead nowhere;
- `members` are names taken from values, such as `len` in `items.len()`. Which declaration they mean
  depends on types.

`dependents` lists the declarations that name this one, and as `possible` those that use a member of the
same name on some value.

**PRO-20.** `run` and `test` run code of the workspace in the interpreter. Such code has no files, no
network, no environment and no clock. It can read the `input` of the request and write to standard output
and standard error, which come back as `stdout` and `stderr`, at most 1 MiB of each. So the same request
has the same response, and running a program that a model wrote is safe. A program with problems does not
run: the error has code -32002 and the diagnostics.

`outcome` says how the code ended, and `about` has the details:

| `outcome` | The code | `about` |
|---|---|---|
| `returned` | came to its end; a test passes | |
| `failed` | failed through its `fails` channel (ERR-14) | |
| `trapped` | trapped (ERR-11) | `what`, and where: `module`, `line`, `col` |
| `undefined` | is unsafe code that broke an obligation (UNS-5) | `what`, and `in` which function |
| `exited` | ended the process | `status` |
| `out_of_steps` | took more than `steps`, by default 20 million | `steps` |
| `stuck` | has only threads that wait for each other, or for nothing | `threads`: what each of them is doing |
| `unsupported` | needs something that this interpreter does not have | `what`, `at` |

`test` returns the counts `passed` and `failed`, and in `tests` an outcome for each test with its `decl`.

**PRO-22.** The interpreter runs threads one at a time, and another one may go on before every operation
that threads can notice. An **order** is a number that decides which one goes on, and which value a load
finds where the memory model allows several (CON-18). The same program with the same input and the same
order does the same. Order 0, the default, changes threads seldom and loads find the last value. A test
that starts threads runs in `orders` different orders, by default 64, as long as they take fewer than 50
million steps together. If one of them goes wrong, that is the outcome of the test, and `order` in the
response is its number; the same number as `order` in a request repeats it.

In each order, two accesses that nothing orders are a data race (CON-9), whether or not they come close to
each other, and the outcome is `undefined`. So most races are found in the first order that has both
accesses. What the interpreter does not show: `compare_exchange_weak` that fails for no reason, waiting that
ends for no reason, and orders of writes to different places that differ from the order in which it runs
them.

**PRO-21.** `type_of` gives the `type` of the expression at a node, as the program writes it. If the place
where it stands uses it as another type, by one of the coercions of TYP-3, that is `used_as`. For the node
of a variable's declaration, the type is the variable's.

## 6. Conformance

**PRO-19.** The files in [protocol/](protocol/) are conversations with a server. Each line is an object
with one member:

- `send`: a message to send, as JSON;
- `send_text`: a line to send as it is;
- `expect`: what the next response has to contain. An object in it matches an object that has at
  least the same members with matching values. A list matches a list of the same length with matching
  elements. Everything else matches only itself;
- `expect_none`: nothing is answered to what was sent last;
- `note`: a comment.

A server conforms if every response matches. Messages, hints and titles are for reading and may be
worded differently, so the conversations do not contain them. `tools/replay.py` plays them against
any server.

*Informative.* The conversations use a scripted client, not a model. They show that the protocol works
as described. They do not show how well a model uses it, which is what experiment E2 is for
(docs/RESEARCH.md).
