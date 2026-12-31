# 10. Compile-time evaluation and attributes

*Draft 0.1. Normative, except where marked informative. The examples in §3 are normative test
cases.*

Opoka has no macros and no preprocessor. Compile-time work is ordinary Opoka code, run by the
compiler with the same semantics it has at run time (TD-008, TD-009). Attributes form a closed set
with fixed meanings, so no annotation can change what code means in a way the specification does
not list.

## 1. Compile-time evaluation

**CMP-1.** These are evaluated at compile time:

- the values of `const` items and the initialisers of `static` items;
- array lengths and constant generic arguments (SYN-45);
- `@discriminant` values (MEM-34) and other attribute arguments;
- `@cfg` predicates (CMP-7).

**CMP-2.** Compile-time evaluation has the semantics of run time. Arithmetic, conversions, traps and
the order of evaluation are the same, and `usize` and `isize` have the target's width. A trap
during compile-time evaluation is a compile error, and so is a constant that depends on its own value. It names the trap and both locations: the
operation that trapped and the item whose evaluation reached it. *Checked by the compiler.*

**CMP-3.** A function can be called at compile time when its effects are at most `[trap]` (EFF-19)
and its body, and every function it calls, uses neither inline assembly, volatile access, foreign
functions nor a feature that only the running CPU can tell (HW-6). No marker is needed, because the effects already say whether a function can
run in the compiler. A constant that calls a function with other effects breaks this rule, and not
EFF-19. Unsafe code may run at compile time. The compiler's interpreter detects undefined behaviour
there and reports it as a compile error (TD-023). *Checked by the compiler.*

**CMP-4.** Compile-time evaluation is deterministic, and the same inputs always give the same value,
so results can be cached by hash. Each evaluation has a fuel limit counted in interpreter steps. A
package may set the limit with `fuel` in its manifest. Running out of fuel is a compile error that names
the evaluation.

**CMP-5.** Compile-time code performs no I/O. Its only external input is
`core.build.embed("path")`, whose path is written in the call. It gives the contents of a
file as a `static Span[u8]`, which becomes part of the program. The path is relative to the package root, and must be
listed in the manifest's build inputs (MOD-1), where `*` stands for any part of a name. The file's content hash is part of the build's identity (MOD-15).
*Checked by the compiler.*

**CMP-6.** A value computed at compile time must not own heap memory or borrow anything that is not
static. The type of a constant must not need destruction, because every use of the constant would be
one more owner. A static is one value, which is never destroyed, so it may have such a type, and what
it owns is put into it when the program runs: `static LOG: Mutex[Vec[String]] = Mutex.new(Vec.new());`.
Statics may also hold `static` views of literals and
embedded files. A raw pointer in such a value is null, holds an address that the program gives as a
number, or leads into a static or a literal, so a table for C, with names and functions, can be a
static (chapter 11). Code that runs at compile time cannot ask for the address of a static or a
literal as a number (CMP-3): only the linked program has it. *Checked by the compiler.*

**CMP-7.** `@cfg(predicate)` on an item, field, variant or member includes it only when the predicate
holds for the target being built. The predicates are:

| Predicate | Holds when |
|---|---|
| `os("linux")` | the target's operating system is the one named, or `"none"` for freestanding targets |
| `arch("x86_64")` | the target's architecture is the one named |
| `pointer_width(64)` | `usize` has that many bits |
| `target_feature("avx2")` | the CPU feature is enabled for the whole build |
| `feature("name")` | the package feature is enabled; the name must be declared in the manifest (MOD-1) |
| `test` | the build is a test build (MOD-18) |
| `all(p, ..)`, `any(p, ..)`, `none(p, ..)` | all, at least one, or none of the predicates hold |

No predicate tests the build mode or the optimisation level, so code cannot behave differently
in a debug and a release build (P10). An excluded item must still parse, and it is not
type-checked for that target. `opc check --all-targets` checks every target the manifest declares.
The systems are `linux`, `macos`, `windows`, `wasi` and `none`, and the architectures `x86_64`, `aarch64`, `riscv64` and `wasm64`: a name that is none of these would
silently leave its code out.
*Unknown predicates, systems and architectures are rejected by the compiler.*

**CMP-8.** The only generated code in version 0.1 comes from `@derive` (TYP-39). Generated declarations
are materialised: `opc expand` shows them as canonical OP-Text with their own DeclPaths, so they
are never hidden from tools or models (TD-009). User-defined code generators, which would read
types through a typed reflection interface and produce syntax trees, are planned for a later
version.

**CMP-9.** The compile-time queries `size_of[T]()`, `align_of[T]()` and `type_name[T]()` of `core.mem` give the
size, the alignment and a printable name of a type. Each is a constant (MEM-32).

## 2. Attributes

**ATT-1.** These are the only attributes:

| Attribute | Applies to | Meaning |
|---|---|---|
| `@test` | functions | a test (ATT-5) |
| `@bench` | functions | a measurement (ATT-18) |
| `@derive(Trait, ..)` | structs, unions, enums | derived implementations (TYP-39) |
| `@layout(c)`, `@layout(packed)`, `@layout(bits(uN))`, `@layout(tag(uN))` | structs, unions, enums | memory layout (MEM-33 to MEM-36) |
| `@align(N)` | structs, unions, enums, statics, functions | alignment (MEM-37) |
| `@discriminant(n)` | variants | tag value (MEM-34) |
| `@cfg(predicate)` | items, fields, variants, members | conditional compilation (CMP-7) |
| `@export("symbol")` | `extern "c"` functions, statics | exported under that symbol (ATT-6) |
| `@link_name("symbol")` | foreign declarations | the foreign symbol's name (ATT-6) |
| `@interrupt` | functions | an interrupt handler (ATT-7) |
| `@entry`, `@trap_handler`, `@global_allocator` | functions, statics | freestanding entry points (ATT-8) |
| `@section("name")` | functions, statics | placed in a named linker section (ATT-9) |
| `@naked` | functions | nothing but its assembly (ATT-13) |
| `@target_feature("feature")` | functions | compiled with a CPU feature (ATT-10) |
| `@inline(always)`, `@inline(never)`, `@cold` | functions | code-generation hints (ATT-11) |
| `@deprecated("message")` | items, members | uses get a note (ATT-12) |
| `@discardable` | functions | its result may be ignored (ATT-15) |
| `@allow(lint, "reason")` | items, members, fields, variants | a lint is wrong about it (ATT-17) |
| `@must_not_suspend("reason")` | structs, enums | no value may be there while a task waits (ATT-14, CON-26) |
| `@encoded("name")`, `@encoded(default)`, `@encoded(skip)`, `@encoded(camel_case)` | structs, enums, fields, variants | names in formats such as JSON (ATT-16) |

**ATT-2.** An attribute not in the table, an attribute where the table does not allow it, wrong
arguments and a repeated attribute are errors. The exceptions are `@cfg`, which may be repeated, and
all repeated predicates must hold, and `@allow`. *Checked by the compiler.*

**ATT-3.** Attributes change nothing beyond what the table and the rules it cites say. In
particular, no attribute changes the meaning of an expression or a statement.

**ATT-4.** Attributes are written one per line, before the item and after its doc comment, in source
order (CAN-10).

**ATT-5.** A `@test` function has no parameters, and returns `()`. It may have any effects and may
declare `fails E`. It passes if it returns, fails if it fails, and fails if it traps. The test
tool runs each test in a way that lets the run continue when a test traps. Test functions are
compiled only in test builds (CMP-7).

**ATT-6.** `@export("symbol")` gives an `extern "c"` function without generic parameters, or a static, a
fixed, unmangled symbol name, which must be unique in the program. For C, an exported static is `const`,
unless it is a `static var` or its type has a cell or an atomic in it. Foreign code can change an exported
`static var` whenever it runs. In an `extern` block, `@link_name("symbol")` names the foreign symbol
that a declaration refers to, so the declaration itself can follow the naming rules (SYN-46). A symbol
has no quotes, backslashes or spaces in it. *Checked by the compiler.*

**ATT-7.** An `@interrupt` function is what the processor calls for an interrupt or an exception. The
compiler puts code around it that saves every register the function may change, restores them, and
goes back to the interrupted code.

- It has no parameters, or one: `frame: &mut core.arch.InterruptFrame`, the registers of the
  interrupted code, which continues with whatever the function leaves in them. On x86-64, the handler of
  an exception for which the processor gives an error code takes that code too, as `error: u64`. The
  parameter has to be there for exactly those exceptions.
- It returns nothing, or is of type `never`, and cannot fail. Its effects may include only `io` (EFF-19).
- Opoka code can neither call it nor use it as a value. Assembly names it with `in(sym)` (HW-3), to put
  its address in the table that the processor reads. On AArch64, it runs at the exception level EL1.

*Checked by the compiler*, except for which exceptions have an error code.

**ATT-8.** A freestanding executable (MOD-17) marks exactly one function `@entry`, of the type
`fn() -> never`, with any effects. It marks exactly one `@trap_handler`, of the type
`fn(report: &core.trap.TrapReport) effects [io] -> never` (ERR-12). If it uses `Global`, it marks
exactly one static, of a type that implements `Allocator`, as `@global_allocator` (MEM-26). A freestanding
library has a `@trap_handler` if its code can trap, and no `@entry`. In a program for an operating system,
these attributes are errors. *Checked by the compiler.*

**ATT-9.** `@section("name")` places a function or static in the named section of the object file, for
linker scripts and boot code. The name is passed to the linker unchanged. What has a section of its own is
part of the program even if nothing refers to it. *Checked by the compiler:* the name is not empty and has
no quotes or backslashes, and the function has no generic parameters.

**ATT-10.** `@target_feature("feature")` compiles a function as if the CPU feature were enabled. Several
features stand in one text, with commas between them, as in `"avx2,fma"`. Features that these imply are
enabled too. Calling the function from one compiled without that feature is an unsafe operation, because the
CPU running the program might not support it (UNS-7). *Checked by the compiler:* the feature belongs to the
target's architecture and can be used there. The function implements no method of a trait, whose callers
would not know about it. It is not `main`, a test, or something that the machine starts (ATT-7, ATT-8),
because nothing asks the CPU before those run.

**ATT-11.** `@inline(always)`, `@inline(never)` and `@cold` guide code generation and never change
behaviour. An implementation may ignore `@cold`. It honours `@inline` where possible, and states
when it cannot. *Checked by the compiler:* `@inline` takes one of the two words.

```opoka
// accepts
/// Kept apart from its callers, so that a profile shows it.
@inline(never)
@cold
fn refuse(code: u32) {
    trap("refused");
}
```

**ATT-12.** `@deprecated("message")` makes each use of the item a remark of the linter (LNT-17) with the message. It never makes a
build fail.

**ATT-13.** A `@naked` function is its assembly and nothing else: the compiler puts no instruction before
or after it. It is for what no other function can be, such as a table of vectors, the first instructions
of a program or a switch between stacks. It is an `extern "c"` function without generic parameters, and
its body is one `unsafe` block with one `asm` statement, whose operands are all `in(sym)`, with
`options(noreturn)`. The assembly finds the parameters where the C calling convention puts them, and
returns by itself if the function returns. *Checked by the compiler:* the form.

**ATT-14.** `@must_not_suspend("reason")` marks a type whose values must have ended wherever a task may
pause (CON-26), such as access to what a lock protects. The reason is part of the diagnostic, so it says
what would go wrong. *Checked by the compiler.*

**ATT-15.** `@discardable` marks a function whose result is only for those who want it, such as the old value that
`insert` of a map returns. A call of it may stand alone as a statement (ERR-9). If a trait marks a method, that holds for
every implementation of it, as with `next` of an `Iterator`. It does not belong on a function whose
result says that something went wrong. *Checked by the compiler:* the form.

**ATT-16.** `@encoded` changes what `@derive(Encode, Decode)` writes and reads (TYP-39). Without it, a struct is a map
with the names of its fields, a variant without a payload is its name as a text, and any other variant is a map with
one entry, whose key is the name.

- On a field or a variant, a text is the name to use instead.
- On a field, `default` lets the entry be missing, and the field then has the default value of its type. A field whose
  type is an `Option` can always be missing.
- On a field, `skip` leaves the field out in both directions. It has the default value of its type after reading.
- On a type, `camel_case`, `pascal_case`, `kebab_case` or `upper_case` spells all names in it that have no text of their
  own like `fullName`, `FullName`, `full-name` or `FULL_NAME`: the fields of a struct, and the variants of an enum with
  their fields.

Entries that no field has are skipped when a value is read. *Checked by the compiler:* the form.

```opoka
// accepts
use alloc.codec.Decode;
use alloc.codec.Encode;

@derive(Encode, Decode)
@encoded(camel_case)
struct Server {
    host_name: String,
    @encoded(default)
    port: u16,
    @encoded("user")
    account: Option[String],
}
```

```opoka
// rejects: ATT-16
use alloc.codec.Encode;

@derive(Encode)
struct Server {
    @encoded(camel_case)
    host_name: String,
}
```

**ATT-17.** `@allow(lint, "reason")` says that a lint is wrong about a declaration, and why. Lints are remarks about
programs that keep every rule ([LINTS.md](../docs/LINTS.md)); a compiler may have them, and they never decide whether a
program is accepted. It holds for everything in the declaration, and may be repeated for other lints. *Checked by the
compiler:* that there is such a lint, and that there is a reason.

```opoka
// accepts
@allow(unused_item, "the debugger calls it")
fn dump(values: Span[u32]) -> usize {
    return values.len();
}
```

```opoka
// rejects: ATT-17
@allow(unused_item, "")
fn dump(values: Span[u32]) -> usize {
    return values.len();
}
```

**ATT-18.** A `@bench` function measures how long something takes. It has no parameters and returns `()`. What it does
before and after a call of `std.bench.measure` is not measured. Like tests, such functions are compiled only in test
builds (CMP-7), and a tool runs each of them for itself, in a program that is optimised. *Checked by the compiler:* the
form.

```opoka
// accepts
use std.bench;

@bench
fn adding() effects [alloc, block, io, trap] {
    let numbers: Vec[u64] = (0_u64..1000).collect();
    bench.measure("add 1000 numbers", fn [&numbers] () -> u64 {
        return numbers.span().iter().copied().sum();
    });
}
```

```opoka
// rejects: ATT-18
@bench
fn adding(count: u32) {
    assert(count > 0);
}
```

## 3. Examples

**Example 1: a constant that overflows.** The trap happens in the compiler.

```opoka
// rejects: CMP-2
const MOST: u8 = 200;

const BIG: u8 = MOST + 100;
```

**Example 2: a constant computed by a function, accepted.** `kib` has the default effects, `[trap]`,
so it can run at compile time.

```opoka
// accepts
fn kib(n: usize) -> usize {
    return n * 1024;
}

const BUF_LEN: usize = kib(4);

static BUFFER: [u8; BUF_LEN] = [0; BUF_LEN];
```

**Example 3: a constant that would allocate.**

```opoka
// rejects: CMP-3
fn table() effects [alloc, trap] -> Vec[u8] {
    var v: Vec[u8] = Vec.new();
    v.push(1);
    return v;
}

const TABLE: Vec[u8] = table();
```

**Example 4: a naked function that does more.** The assignment would need code of the compiler's own.

```opoka
// rejects: ATT-13
static var READY: bool = false;

@naked
extern "c" fn enter() effects [io] {
    unsafe("only the boot code comes here") {
        READY = true;
        asm("ret", options(noreturn));
    }
}
```

**Example 5: a build-mode predicate.** There is none (CMP-7).

```opoka
// rejects: CMP-7
@cfg(debug)
fn trace(message: str) effects [io] {
}
```

**Example 5: an attribute that does not exist.**

```opoka
// rejects: ATT-2
@inline_always
fn hot(x: u32) -> u32 {
    return x * 3;
}
```

**Example 6: a test with a parameter.**

```opoka
// rejects: ATT-5
@test
fn adds(x: u32) {
    assert(x + 1 > x);
}
```
