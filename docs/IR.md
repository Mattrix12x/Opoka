# The intermediate representations

A checked program goes through two representations on its way to machine code:

| | MIR, the graphs | LIR, the low-level representation |
|---|---|---|
| Crate | `opoka-mir` | `opoka-lir` (no dependencies) |
| Types | Opoka's | what a machine has: `i32`, `ptr`, `f64`, vectors |
| Values | places: locals and their parts | SSA: each value is defined once, and blocks have parameters |
| Memory | where a value lies is not decided | explicit loads, stores and slots of the stack frame |
| What it knows | moves, borrows, destruction, failure | facts about pointers and numbers |
| Used by | ownership checks, interpreter, LIR | optimiser (`docs/OPTIMISER.md`), backends |
| See it | `opc emit --mir FILE` | `opc emit FILE`, optimised with `--release` |

`opoka-lower` translates the first into the second. TD-070 says why there are two, and why neither is
LLVM IR or MLIR. Both are **verified each time they are made**, also in released compilers, so that a pass
which makes something malformed is stopped where it happens (TD-072). A backend verifies what it gets once
more.

## 1. MIR

A function is a graph of blocks over its locals. Every operation is explicit: moves and copies,
borrows, checks that can trap, destruction, and what runs when a call fails. `mir.rs` documents each
operation where it is declared.

| Rule | What the verifier demands |
|---|---|
| MIR-1 | Every local and block that is named exists. |
| MIR-2 | Each step of a place (`.field`, `*`, `[i]`, variant) is possible for the type before it, and arrives at the type that it says. |
| MIR-3 | Operands and results have the types that their operation needs. Orders of atomic operations are allowed for them. |
| MIR-4 | The end of a block fits: cases are different, a call has as many arguments as parameters, a function that fails has an error. |
| MIR-5 | Nothing is read that holds no value on some way there. |
| MIR-6 | Nothing is destroyed twice, and nothing that needs destruction is forgotten. An array takes such a value once. |
| MIR-7 | What is only there for the ownership checks is gone when a graph is ready to run. |

A graph is verified after it is made (`Stage::Lowered`) and after `elaborate` has decided what is
destroyed where (`Stage::Ready`).

### Text

`opc emit --mir` prints the graphs that a program needs, and `opoka_mir::text::Names` reads them back
as the same graphs. The first lines of a function that adds the elements of a view:

```
graph "sum.sum" in sum params 1 counters _5 {
  let _0: i64
  let _1: Span[i64] "items" !9:8+16
  let _2: i64 "total" !10:5+14
  let _3: Span[i64] !11:5+43
  …
b0:
  _2 = const i64 = 0 !10:17+1
  _3 = _1 !11:14+5
  _4 = view.length _3 !11:14+5
  _5 = const usize = 0 !11:14+5
  goto b2 !11:14+5
```

- `_0` is the result, then come the parameters, then everything else. `error _4` in the first line names
  the local that holds the error when the function fails, and `counters` those of loops over views.
- A place is a local and steps: `.d` is what a pointer leads to, `.2` a part, `.v1` a variant and
  `[_5]` an element. A step whose type is not the usual one is followed by the type in braces.
- An operand is a place (a copy), `move` and a place, or `const TYPE = VALUE`. `array [x; 9]` repeats an
  operand, and `constants value m.ZERO * 9` the value of a named constant, which need not be `Copy`.
- Names are full paths; `'2` stands for the second declaration with the same path. A closure is
  `closure`, the function around it and its number there.
- `!11:14+5` is the line, the column and the length of the source, with `MODULE:` in front if it is
  another module. Without a length, the compiler has added the code.

### Functions that can pause

When a graph of a function with `suspend` is made ready to run, it is written anew as a state machine (`tasks.rs`,
TD-126), so nothing after this has to know what pausing is. Its **frame** is a tuple: the number of the place where it goes
on, the parameters and variables that are needed after some pause, and room for the frames of the functions that it
awaits, which it uses one after the other. For

```opoka
fn add(a: &u32, n: u32) effects [suspend, trap] -> u32 {
    var sum: u32 = *a;
    await task.pause();
    sum += n;
    return sum;
}
```

there are these graphs, here without the places in the source:

```
graph "mir.add.begin" in core.alloc params 3 {
  let _1: PtrMut[u8]
  let _4: PtrMut[(u32, &u32, u32, u32, [u128; 1])]
  …
b0:
  _4 = convert bits _1
  _4.d.0 = const u32 = 0
  _4.d.1 = _2
  _4.d.2 = _3
  …
graph "mir.add" in mir params 3 {
  …
b0:
  _4 = convert bits _1
  switch _4.d.0 to [0: b2, 1: b5] else b9
b2:
  _4.d.3 = _4.d.1.d
  …
  _9 = call task begin core.task.pause with (_8) -> b4
b4:
  _4.d.0 = const u32 = 1
  goto b5
b5:
  …
  _13 = call task resume core.task.pause with (_11, _2, _12) -> b6
b6:
  switch _13 to [0: b3, 1: b7] else b8
b3:
  _0 = const u32 = 0
  goto b1
b7:
  …
  _4.d.3 = checked add _4.d.3, _4.d.2
  _5 = _4.d.3
  _3.d = _5
  _0 = const u32 = 1
  goto b1
```

- `begin` puts the arguments into the frame. The second graph lets the run go on. Its parameters are the frame, what the
  executor has given for this time, the place for the result and, if the function can fail, the one for the error. It
  returns 0 if the run has paused, 1 if it has returned, and 2 if it has failed.
- An `await` begins the callee in the room of the frame, notes its own number and lets the callee go on. If that has
  paused, so has the caller; next time, the first `switch` leads back to the same place.
- What lies in the frame: what may hold a value at a pause and is used later, and everything whose address is taken while it
  lives across one. All else stays a local.
- A frame has a size only if the callees are known and none of them is the function itself (CON-25).

## 2. LIR

### Example

```lir
lir 1
target "x86_64-linux"
file "sum.op"

data @text.0 align 1 = "addition overflows"
data @text.1 align 1 = "sum:12:9"

fn import @report_trap (ptr, i64, ptr, i64) noreturn may [io]

fn @sum.sum "sum.sum" in 0:9 (v0: ptr noalias readonly nonnull align 8, v1: i64) -> i64 may [trap] {
b0:
  v2 = int i64 0 !10:17
  jump b2(v2, v2) !11:14
b1:
  return v3 !14:5
b2(v3: i64, v4: i64):
  v5 = icmp.ult i64 v4, v1 !11:14
  br v5, b3, b1 !11:14
b3:
  v6 = offset v0, v4 * 8 !11:14
  v7 = load i64 v6 !12:9
  v8, v9 = sadd.over i64 v3, v7 !12:9
  br v9, b4, b5 unlikely !12:9
b4 cold:
  v10 = addr @text.0 !12:9
  v11 = int i64 18 !12:9
  v12 = addr @text.1 !12:9
  v13 = int i64 8 !12:9
  call @report_trap(v10, v11, v12, v13) !12:9
  trap !12:9
b5:
  v14 = int i64 1 !13:5
  v15 = add i64 v4, v14 !13:5
  jump b2(v8, v15) !13:5
}
```

### Text

`opc emit` writes this form, and `opc check`, `build` and `run` take it from a `.lir` file. What is
written is read back as exactly the same module.

```ebnf
module    = "lir" "1" [ target ] { file | data | function } ;
target    = "target" STRING [ "with" STRING ] ;                (* the machine, and what its processor has *)
file      = "file" STRING ;                                    (* positions refer to it by its number *)
data      = "data" [ linkage ] NAME [ "write" ] "align" INT [ section ]
            [ "=" piece { "," piece } ] [ "with" address { "," address } ] ;
section   = "section" STRING ;                                 (* what has its own stays in the program *)
piece     = STRING | "zero" INT ;
address   = INT ":" NAME [ offset ] ;                          (* the linker writes it at this offset *)
function  = "fn" [ linkage ] NAME [ STRING ] [ "in" INT ":" INT ] [ "c" ]
            "(" [ param { "," param } ] ")" [ "->" result | "->" "(" result { "," result } ")" ]
                                                               (* one "..." can stand among the parameters *)
            { "cold" | "noreturn" | "inline" | "noinline" | "naked" | "aligned" INT | section
            | "with" STRING | may } [ body ] ;                     (* what the processor needs for it *)
may       = "may" "[" [ EFFECT { "," EFFECT } ] "]" ;          (* alloc, block, io, suspend, trap *)
linkage   = "export" | "import"                                (* neither: only this module sees it *)
          | "weak"                                             (* exported, unless another part of the program does it *)
          | "hidden" ;                                         (* only other parts of the same program see it *)
param     = [ VALUE ":" ] type { fact } ;
fact      = "noalias" | "readonly" | "nonnull" | "bytes" INT | "align" INT | "range" INT ".." INT
          | "zext" | "sext" | "copied" | "result" ;                (* the calling convention of C *)
body      = "{" { "slot" SLOT INT "align" INT } { block } "}" ;
block     = BLOCK [ "(" VALUE ":" type { "," VALUE ":" type } ")" ] [ "cold" ] ":" { inst } end ;
inst      = [ VALUE { "," VALUE } "=" ] operation [ "!" [ INT ":" ] INT ":" INT ] ;   (* [file,] line, column *)
NAME      = "@" WORD | "@" STRING ;    VALUE = "v" INT ;    BLOCK = "b" INT ;    SLOT = "s" INT ;
```

A module is for one machine: sizes, foreign calls and assembly in it are those of its target, and code comes from
it for no other one. `opc targets` lists the names. A text without a target is for the machine of `--target`, or the
one that the compiler runs on.

A position names its file only if it is another one than that of the function, as for code that was inlined.
A `//` starts a comment. Values can have any numbers in a text; they are numbered again when it is read.
The first block is the entry, and its parameters are those of the function.

### Types

`i8` `i16` `i32` `i64` `i128`, `f32` `f64`, `ptr` and `ptr1` to `ptr255`, and vectors such as `i32x4`.

- Integers have no sign; operations do. A `bool` is an `i8` that is 0 or 1. A number of Opoka that has
  fewer bits than its bytes is extended to them as its type says, and stays so after each operation.
- `ptr` is an address in the memory that programs use. `ptrN` is one in the address space N, for
  machines that have several.

### Values and memory

- Every value is some definite value. There is nothing like LLVM's `undef` or `poison`.
- A load reads memory that something has stored to. One that may read other bytes says `unwritten`, as when a
  struct is moved with the bytes between its fields, or an enum with what its variant does not have. It gives some
  number that nobody knows, and another load of the same bytes may give another one. `copy` moves such bytes too,
  and they stay so (TD-088).
- An address is a base and an offset: `v3+16`, `s0+8`, `@text.4`. The base is a value, a slot or data.
- A pointer reaches the slot, the data or the allocation that it was made from. `ptr.to.int` shows an
  address, and `int.to.ptr` makes a pointer that reaches what has been shown (UNS-11).
- A slot belongs to one call of a function. Nothing has stored to it when the function starts.
- One slot has at most 2^30 bytes, and so has all data of a module together (TD-077).
- The memory model is that of the language (CON-18).

The program is **undefined**, and an optimiser may assume that this never happens, if

- a fact does not hold, or an access is not aligned as it says;
- an access reaches no memory, or writes to data that is not `write` or that a load calls `constant`;
- a load without `unwritten`, or an atomic access, reads bytes that nothing has stored to;
- a divisor is 0, or a signed quotient does not fit;
- `copy` without `overlap` has ranges that overlap;
- `unreachable` is reached, or a `noreturn` function returns;
- there is a data race, or assembly does what it does not say.

### Facts

What Opoka's types guarantee arrives as facts about parameters, results and loads. `opc emit
--test-facts` writes a program that tests all of them while it runs, except `noalias`, and that loads read what has
been written. The interpreter of LIR tests the second (§4).

| Fact | Meaning | Comes from |
|---|---|---|
| `noalias` | While the function runs, the memory reached through this pointer, or one calculated from it, is reached in no other way if anything writes to it. | `&mut T`; `&T` if nothing in `T` changes behind a shared borrow; memory that a caller gives |
| `readonly` | Nothing is written through it. | the same `&T` |
| `nonnull` | It is not null. | borrows, views, function pointers |
| `bytes N` | N bytes can be read behind it at any time while the function runs. | borrows of types that do not change by themselves |
| `align N` | The address is a multiple of N. | borrows, views |
| `range A..B` | The number is from A to B, without a sign. On loads too. | `bool`, `char`, tags of enums, narrow integers |
| `zext` `sext` | A caller or callee in C extends the number to a register so. | `extern "c"` |
| `copied` | The call copies the `bytes N` behind it to the stack, among the arguments. For the function, this is the address of the copy, which belongs to it. | structs that C passes in memory |
| `result` | The place that the caller has for the result. | structs that C returns in memory |

Memory inside `Interior` can change behind a shared borrow, and memory inside `Volatile` at any time, so
borrows of them have neither `noalias`, `readonly` nor `bytes`.

A variadic function of C is declared with `...` behind the parameters that have names. Each call of one has a
signature of its own, which says behind `...` what this call gives besides:

```
fn import @printf c (ptr nonnull, ...) -> i32 may [io]

  v3 = func @printf
  v4 = call v3(v0, v1, v2) as c (ptr, ..., i32, f64) -> i32 may [io]
```

`may [..]` lists what a function may do besides calculating and using memory, by the names of Opoka's
effects. What is not listed, it does not do. Without the list, it may do anything. Every function may
also run forever or exhaust the stack (EFF-2). `cold` and `inline`/`noinline` are hints.

The list does not come from the declaration of the function. The library may say that an effect is
counted elsewhere, as it does for what formatted text is written to. `effects::infer` therefore follows
what functions consist of and what they call (TD-078):

- a `volatile` access and assembly that is not `pure` are `io`, and an imported function does what it
  declares;
- a block that ends with `trap` is `trap`, and what stands in it is part of the trap, such as the report;
- a call through a pointer does what any function of the same machine types may do whose address the
  module takes or which it exports. For `extern "c"` pointers, what their type declares comes on top.

### Operations

`T` is a type, and `a`, `b` … are values. Integer operations take vectors of integers and float
operations vectors of floats where the last column says so; they work lane by lane.

| Operation | Result | Vectors |
|---|---|---|
| `int T n`, `float T x` | A number. Floats that are not finite are written by their bits. A `ptr` can be a number too. | |
| `func @f` | The address of a function. | |
| `addr A` | An address as a value. | |
| `offset p, n * S` | `p` moved by `n` times S bytes; `n` is an `i64` with a sign. | |
| `add` `sub` `mul` `and` `or` `xor` `neg` `not` | Modulo 2^N. | yes |
| `smin` `smax` `umin` `umax` | The smaller or the larger, with or without a sign. | yes |
| `sdiv` `srem` `udiv` `urem` | Rounds toward zero. | |
| `shl` `lshr` `ashr` | The amount counts modulo the width. | |
| `sadd.over` and `uadd`, `ssub`, `usub`, `smul`, `umul` | The result modulo 2^N, and an `i8` that is 1 if the exact one is another. | |
| `popcnt` `clz` `ctz` `bswap` `bitrev` | Bits. Of 0, `clz` and `ctz` give the width. | |
| `fadd` `fsub` `fmul` `fdiv` `fneg` `fabs` `sqrt` | IEEE 754, rounded to nearest. Which NaN comes out is not said. | yes |
| `floor` `ceil` `ftrunc` `nearest` | Whole numbers; `nearest` takes halves to the even one. | yes |
| `frem` `copysign` | The remainder with the sign of the first; the size of the first with the sign of the second. | |
| `icmp.C`, `fcmp.C` | 1 or 0 as an `i8`; for vectors, all ones or zeros in each lane. With a NaN only `ne` holds. | yes |
| `select T c, a, b` | `a` if `c` is not 0, else `b`. | |
| `reduce` `sext` `uext` | The low bits; extended by the sign or by zeros. | |
| `fpromote` `fdemote`, `sint.to.float` `uint.to.float` | The nearest number, halves to even. | |
| `float.to.sint` `float.to.uint` | Toward zero, clamped to the type; NaN gives 0. | |
| `bits T a` | The same bits as another type of the same size, not a pointer. | |
| `ptr.to.int` `int.to.ptr` `space` | Between addresses, numbers and address spaces. | |
| `load T A`, `store T v, A` | `align N` if it is not the size, `volatile`, and for loads `constant`, `range` and `unwritten`. | |
| `copy to, from, n align N [overlap]`, `fill to, byte, n align N` | Bytes. | |
| `atomic.load` `atomic.store` `atomic.OP` `atomic.cas` | With an order (CON-16). `OP` is `swap`, `add`, `sub`, `and`, `or`, `xor` or a minimum or maximum. They give the value before. Up to 8 bytes. | |
| `fence O [signal]`, `pause` | CON-17; a hint for loops that wait. | |
| `call @f(..)`, `call p(..) as SIGNATURE` | A function that is known, or one behind a pointer. The signature is written as in a declaration, with `c` and `may`. | |
| `splat` `lane` `with.lane` `shuffle` | Vectors of 2 to 64 lanes. | |
| `asm "…" [..] options` | Instructions of the target (HW-3). An operand `@f` or `@d+8` is no value: its name stands in the text. | |

A `volatile` access happens exactly once, as it stands, and in order with other ones and with calls
that have the effect `io` (HW-1).

A block ends with `jump`, `br c, b1, b2 [likely | unlikely]` (to the first if `c` is not 0), `switch`,
`return`, `trap` (which stops the program) or `unreachable`. Each target gets the values for the
parameters of its block.

### Rules

| Rule | What the verifier demands |
|---|---|
| LIR-1 | Every value, block, slot, function, file and datum that is named exists. |
| LIR-2 | A value is defined once, and on every way to a use the definition comes first. |
| LIR-3 | Operands and results have the types that their operation needs, and constants fit theirs. Code for a kernel has no floats and no vectors. |
| LIR-4 | A block gets as many values as it has parameters, of their types. Nothing leads to the first block, whose parameters are those of the function. The cases of a switch are different. |
| LIR-5 | Calls and returns fit the signature. |
| LIR-6 | Alignments are powers of two. Accesses to slots and data stay inside, and data is written only if it is `write`. Atomic accesses have 1, 2, 4 or 8 bytes and an order that they can have. |
| LIR-7 | A fact fits the type that it is about. `copied` and `result` are only in signatures of C, with `bytes` and `align`; `result` is the first parameter, and then there are no other results. Only a signature of C has `...`, and no function with a body. |
| LIR-8 | Assembly names operands that it has, uses no register twice, and its options agree. A `naked` function is one block of assembly that names only functions and data, and does not return. |
| LIR-9 | Names are there once. What is imported has no content, and everything else has. Addresses in data do not overlap. The data is not larger than allowed. |
| LIR-10 | `may` is complete: a function says the effects of what it consists of and calls, and a call through a pointer those of every function that it can lead to. |

Problems in a `.lir` file are reported with their lines. `Module::functions` and the text say the same;
nothing about a module is known that its text does not say.

## 3. From graphs to LIR

- **Every local gets a slot**, and every use of it is a load or a store. `promote` then turns each part
  of a slot whose address stays inside the function into values, and gives blocks parameters where ways
  with different values meet. Blocks that only follow one another become one.
- **Values are taken apart** into their scalars, up to eight. A struct, a tuple or an enum such as
  `Option[i64]` therefore needs no memory if nobody asks for its address.
- **Calls between Opoka functions** pass a value of one or two scalars as these scalars, and everything
  else by the address of memory that belongs to the callee until it returns. A result of one or two
  scalars is returned so; others go to memory whose address is the first parameter. A function that can
  fail returns 1 or 0 first, then the result if it is one scalar, and stores the error where a hidden
  parameter says. `extern "c"` functions follow the C ABI, for numbers and pointers so far.
- **Constants and statics** are calculated by the interpreter (CMP-1) and copied out of its memory with
  everything that they point to.
- **Trait objects** have a table: what destroys the value or null, its size, its alignment, then its
  methods. Loads from it are `constant`.
- **Checks** lead to `cold` blocks that report the trap (ERR-12). What cannot be reached, as after a call
  that never returns, ends with `unreachable`.
- The **order** of an atomic operation that only the running program knows becomes `seq_cst`, which is
  right in place of every other one. That is so inside `Atomic`'s methods until they are inlined.

## 4. What runs LIR

### The interpreter

`opoka_lir::run` executes a module as this document says, and is the reference for everything that changes or
translates LIR. It stops with a message where a program is undefined: at a fact that does not hold, an access that
is not aligned or leaves its memory, a load of what nothing has written, a wrong division. It does not notice data
races or a wrong `noalias`. `fold.rs` defines the arithmetic, and the optimiser uses the same definition to calculate
numbers.

### The LLVM backend

`opoka-codegen-llvm` writes a module as LLVM IR in text, and Clang makes an object of it (TD-085). `opc emit --llvm`
shows the text. Operations of LIR that LLVM defines differently become several: shifts count modulo the width,
conversions from floats clamp, comparisons give an `i8`. Facts become attributes and metadata, `cold` and `likely`
too. Nothing gets a flag that would make `poison`, and what an `unwritten` load gives is frozen, so that there is no
`undef` either. Atomic operations keep their orders. Assembly goes in as it is, with the registers that `opoka-asm`
has chosen.

### The Cranelift backend

It takes a module of LIR and nothing else. What Cranelift lacks becomes several operations or a call of
the C compiler's support library: division, products and conversions of 128 bits, `frem`, conversions
that clamp to 8, 16 or 128 bits, slots aligned to more than 16 bytes, shuffles, and products of bytes.
Every atomic operation is `seq_cst` there. Each block of assembly becomes a function that the system's
assembler makes. Vectors have 16 bytes, and there is one address space; the rest is refused with a
message. A function with a large frame touches it page by page, so an exhausted stack always ends at the page
that guards it.

## 5. How this is tested

| What | Where |
|---|---|
| All graphs and all LIR of the test programs are valid, and their text reads back as the same graph or module | `opoka-query/tests/graphs.rs`, `opoka-lower/tests/programs.rs` |
| 11 kinds of damage to MIR and 18 to LIR, done to real functions in every possible place, are each found by the right rule | the same |
| Texts that break each rule of LIR, and what `promote` does | `opoka-lir/tests/lir.rs` |
| Damaged texts never crash the reader, the verifier or the backend, and what is valid gets code or one of the messages of section 4 | `opoka-codegen-cranelift/tests/damage.rs` |
| 699 operations on 286,510 inputs give what Rust calculates, through both backends and in the interpreter of LIR | `opoka-codegen-cranelift/tests/operations.rs` |
| All test programs give the right result in the interpreter of LIR, before and after they are optimised | `opoka-lower/tests/programs.rs`, `opoka-opt/tests/programs.rs` |
| Functions that pause do the same as without pauses, and as in Rust | `tests/run/tasks.op`, `tests/hosted/await.op`, `tests/tools/behaviour.py --pauses` |
| The facts of all test programs hold while they run, also with threads, and wrong facts are found | `opoka-driver/tests/programs.rs` |
| The effects that Opoka's checker accepts cover what the code of each function does | `opoka-lower/tests/programs.rs` |
| Programs do the same interpreted, compiled, and compiled from their LIR as text | the same |
