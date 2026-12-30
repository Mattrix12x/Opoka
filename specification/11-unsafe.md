# 11. Unsafe code, foreign functions and hardware

*Draft 0.1. Normative, except where marked informative. The examples in §5 are normative test
cases.*

Safe Opoka has no undefined behaviour (TD-023). Some code cannot be checked by the compiler:
allocators, device drivers, foreign calls and lock-free structures. That code is written in
unsafe blocks, each of which states why it is sound, and is wrapped in safe interfaces. This
chapter lists every unsafe operation, the obligations each one carries and what breaking them
means.

## 1. The unsafe boundary

**UNS-1.** An unsafe function and an unsafe trait state their obligation in a `safety` clause:

- `unsafe fn at(base: usize) -> Uart safety "base is the address of a UART block no other code uses"`
  states what every caller must guarantee.
- `unsafe trait Allocator safety ".."` states what every implementation must guarantee.

The clause is required on every unsafe function and unsafe trait, and allowed nowhere else. Its
string must not be empty. *Checked by the compiler.*

**UNS-2.** An unsafe block, `unsafe("reason") { .. }`, and an unsafe impl,
`unsafe("reason") impl Send for Uart { }`, state why the obligations they take on hold. A block
justifies the unsafe operations inside it, and an impl justifies the trait's obligation for that
type. The justification must not be empty. Tools list every justification with its location
(MOD-3). *Checked by the compiler.*

**UNS-3.** These are the unsafe operations, and each is allowed only inside an unsafe block:

1. calling an unsafe function, including a foreign function (FFI-4);
2. reading or writing through a `Ptr` or `PtrMut`, offsetting one, or making a borrow or a view
   from one (UNS-11);
3. reading a field of a union (TYP-17);
4. reading, assigning or borrowing a `static var`, or any foreign static (MEM-31, FFI-3);
5. inline assembly (SYN-25);
6. calling a `@target_feature` function from a function compiled without that feature (UNS-7);
7. discarding a linear value with `core.mem.forget` (TYP-32).

Implementing an unsafe trait requires an unsafe impl (UNS-2). Nothing else is unsafe. *Checked by
the compiler.*

**UNS-4.** The body of an unsafe function is not an unsafe block. Unsafe operations inside it need
their own unsafe blocks, each with a justification, which may rely on the function's `safety`
clause. *Checked by the compiler.*

Rationale: Rust treated the body of an `unsafe fn` as one unsafe block until the 2024 edition. A
whole body without justifications is hard to review, and the edition changed it for that reason.
Opoka starts with the stricter rule.

**UNS-5.** Breaking an obligation of an unsafe operation is **undefined behaviour**. The
specification gives such a program no meaning, and the compiler may assume it never happens.
These are the kinds of undefined behaviour:

- reading uninitialised memory as a typed value;
- producing a value that is invalid for its type. Examples are a `bool` other than 0 or 1, a
  `char` that is not a scalar value, an enum tag that names no variant, a null, dangling or
  misaligned borrow, a view whose pointer and length do not denote live memory, and a `str` that
  is not UTF-8;
- accessing memory outside the allocation a pointer is derived from, or after the allocation is
  freed (UNS-11);
- breaking the aliasing rules (UNS-6);
- a data race, or mixing atomic and non-atomic access to one location (CON-19);
- calling a function through a pointer of a different type or calling convention;
- executing an instruction the CPU does not support (UNS-7);
- breaking the obligation of an unsafe function or trait (UNS-1);
- a foreign function or an inline-assembly block doing something its declaration does not
  allow, including effects it does not declare (EFF-18, HW-3).

Safe code cannot cause any of these. When a safe program reaches undefined behaviour, the unsafe
code it reached is at fault (UNS-8).

**UNS-6.** A borrow or view made from a raw pointer must follow the rules of chapter 05 for as long as it is live. While an exclusive one is
live, the memory it covers is accessed only through it. While a shared one is live, the memory is not written, except inside `Interior` types and,
by a device, inside `Volatile` ones. *Checked by the compiler*, when the interpreter runs the code. Precisely:

- A **loan** covers some bytes, is exclusive or shared, and has a loan that it was made through, or none. It arises when a borrow or view is made
  from a raw pointer, and when a function is called with an argument whose type is a borrow, a view or `str`. A loan of the second kind is **held** until the function
  returns; then what was made through it counts as made through the loan before it.
- There is no loan for a shared borrow of a type with an `Interior` or a `Volatile` in it, for an exclusive one of a type with a `Volatile` in
  it, and for trait objects. Parts behind a pointer do not count.
- A pointer, borrow or view carries the loan that it was made through, wherever it is stored. One made from an address (UNS-11) carries none that anybody knows, and
  what is done through it is not a violation of this rule.
- An access goes **through** a loan if the pointer that it uses carries it or one that was made through it. An access **conflicts** with a loan if they have a byte in common and
  the access writes and the loan is shared, or the access does not go through the loan and either writes or the loan is exclusive. Giving memory back writes all of it.
- An access that conflicts with a held loan is undefined behaviour. Another loan is lost by it, for the bytes in common.
- Following a borrow or view to bytes for which its loan is lost is undefined behaviour. So is it for the loans that this one was made through, up to and
  including the first that was made from a raw pointer.

Raw pointers may alias freely, may be used after a borrow that they were made of, and accesses through them happen in program order. The model is informed by Tree Borrows. It is simpler because
the ownership rules already order the borrows that safe code makes, so only the two kinds above need a loan (TD-023, TD-188).

**UNS-7.** A function marked `@target_feature("f")` (ATT-10) can be called safely only from functions
compiled with feature `f`, and from the closures in them. Any other call is unsafe, and its justification
must state why the CPU running the program supports `f`, for example because the program checked it with
`core.arch.has_feature` (HW-6). Elsewhere, such a function is not a value either, because whoever gets it
would not know what it needs. *Checked by the compiler.*

**UNS-8.** A safe function that contains unsafe blocks must be **sound**: no safe caller, passing any
arguments that type-check, can cause undefined behaviour through it. This is the obligation that
justifications document. It is what makes the structure of safe wrappers around unsafe cores, as
in [hardware.op](examples/hardware.op), safe to depend on (TD-031).

**UNS-9.** `unsafe("..") impl Send for T` and `impl Sync` assert the properties of CON-2 for a type the
compiler could not derive them for, typically one that holds raw pointers. The justification
explains why moving or sharing a value cannot cause a data race.

**UNS-10.** The compiler's interpreter, which runs tests and compile-time code, stops with a report at each of these: memory
that nobody has written is used as a value; a `bool`, a `char` or a tag has a value that its type does not have; an access, a
borrow or a view is null, not aligned, outside of the allocation or the variable that its pointer was made of, or in memory that
has ended; a pointer is moved out of what it points into; a call goes to something that is no function, or gives it another number of
arguments; memory is given back twice or in part; two threads race (CON-9); the aliasing rules
(UNS-6) are broken. *Checked by the compiler.* It does not notice that a `str` is not UTF-8, that memory is given back with another layout, or what foreign code does.

## 2. Raw pointers

**UNS-11.** `Ptr[T]` and `PtrMut[T]` (TYP-26) carry **provenance**: the allocation, static or device
region they were derived from.

- Making them is safe: `Ptr.from(&x)` and `PtrMut.from(&mut x)` take a borrow, `Ptr.null()` gives
  null, and `PtrMut.from_address(a)` takes an address.
- `PtrMut.from_address(a)` has the provenance of whatever allocation or device region exists at
  `a`. This is the exposed-provenance model.
- Comparing pointers and reading `p.addr()` are safe.
- `p.read()` and `p.write(v)` are unsafe. They require `p` to be non-null, aligned, within its
  provenance and pointing to initialised memory valid for `T` (for `read`).
- `p.add(n)` and `p.sub(n)` are unsafe. They require the result to stay within the same
  allocation, or one element past its end.
- `p.as_ref()` and `p.as_mut()` make borrows. `Span.from_raw(p, n)` and `SpanMut.from_raw(p, n)`
  make views. All are unsafe, and they require what `read` requires, for the whole range, and
  the aliasing rules of UNS-6 for as long as the result is live. A borrow made by `as_mut(&mut self)`
  depends on the pointer variable it was called on (MEM-18).

## 3. Foreign functions

**FFI-1.** `extern "c" { .. }` declares functions and statics defined by foreign code, with the C ABI.
`pub extern "c" fn` and `pub unsafe extern "c" fn` define an Opoka function with the C ABI. The only
ABI string in version 0.1 is `"c"`. The library itself declares in `extern "intrinsic"` what the compiler does without a function; for programs
that is an error, because nothing would keep them safe there. *Checked by the compiler.*

**FFI-2.** The parameter and result types of a foreign or exported function must be FFI-safe, and the type
of a foreign or exported static is FFI-safe or an array of FFI-safe types:

- integers, `f32`, `f64` and `bool`;
- `Ptr[T]` and `PtrMut[T]`;
- `extern "c" fn` types, and `Option` of one, which is a nullable function pointer;
- structs, unions and enums with `@layout(c)`, and structs and unions with `@layout(packed)`, whose
  fields are FFI-safe or arrays of FFI-safe types;
- enums with `@layout(tag(uN))` whose variants have no payload, and structs with `@layout(bits(uN))`;
- `()` and `never` as a result.

A value of such a type travels exactly as the C compilers of the target pass it.

Arrays by themselves, borrows, views, `str` and other Opoka types are not FFI-safe: pass a pointer,
and a length where one is needed. *Checked by the compiler.*

| Opoka | C |
|---|---|
| `i8` to `i64`, `u8` to `u64` | `int8_t` to `int64_t`, `uint8_t` to `uint64_t` |
| `i128`, `u128` | `__int128`, `unsigned __int128` of GCC and Clang |
| `isize`, `usize` | `ptrdiff_t`, `size_t` |
| `core.c.Int`, `Long`, `Char` and others there | `int`, `long`, `char`: as large as on the target |
| `f32`, `f64` | `float`, `double` |
| `bool` | `_Bool` |
| `Ptr[T]`, `PtrMut[T]` | `const T *`, `T *` |
| `Ptr[core.c.Void]`, `PtrMut[core.c.Void]` | `const void *`, `void *` |
| `extern "c" fn(..) -> R` | a function pointer that is not null |
| `Option[extern "c" fn(..) -> R]` | a function pointer, or null |
| `@layout(c)` struct, union | `struct`, `union` with the same fields |
| `@layout(packed)` struct, union | `struct`, `union` with `__attribute__((packed))` |
| `@layout(c)` enum without payloads | `enum`, an `int` |
| `@layout(c)` enum with payloads | `struct` of an `int` and a `union` of a `struct` for each payload |
| `@layout(tag(uN))` enum, `@layout(bits(uN))` struct | `uintN_t` |

**FFI-3.** A foreign static is declared without an initialiser, as in
`@link_name("environ") static var ENVIRONMENT: Ptr[Ptr[u8]];`. Reading, writing or borrowing one is
unsafe, even when it is declared without `var`, because foreign code may change it. *Checked by the
compiler.*

**FFI-4.** Calling a foreign function is unsafe. The justification covers the foreign function's own
preconditions. It also covers that its declaration matches its definition: the parameter types,
the result type and the effects (EFF-18). Calls through a value of the type `extern "c" fn(..)` are
unsafe in the same way, whoever defined the function. So a foreign or an unsafe function with the C
ABI can be such a value, for example to be a callback for C, while no other unsafe function can be a
value (UNS-3). *Checked by the compiler.*

**FFI-5.** An exported function (`pub extern "c" fn` with `@export`, ATT-6) has no `fails` clause.
C callers can pass anything. A function that is right only if they keep a promise, for example that a
pointer leads to so many bytes, is unsafe like any other (UNS-8): it is written `unsafe extern "c"
fn`, its `safety` clause tells the promise, and its callers in Opoka need an unsafe block. `checksum`
in [hardware.op](examples/hardware.op) is an example.

**FFI-6.** The manifest or the command line lists the foreign libraries to link. There is no attribute
that links a library.

**FFI-7.** The declaration of a variadic function of C ends its parameters with `...`, behind at least
one that has a name, as in `fn printf(format: Ptr[u8], ...) effects [io] -> c.Int;`. A call gives any
number of arguments there, each of an FFI-safe type. C turns small numbers into
larger ones in this place, and Opoka does so only where it is written: `bool`, `f32` and integers of
fewer than 32 bits are refused, and `i32.from(x)` or `f64.from(x)` is what C would make. An integer
literal that has no other type is an `i32`, or an `i64` if it does not fit, as in C. What the function
expects there belongs to the justification of the call. A variadic function can be called and is no
value, and Opoka cannot define one. *Checked by the compiler.*

**FFI-8.** Nothing unwinds through a function of Opoka. An exception of C++, a panic of Rust or a
`longjmp` that would leave one is undefined behaviour, so foreign code that is called stops them, and
the justification of the call covers that. A trap ends the program, also in a function that C has
called.

**FFI-9.** A string of C is a pointer to bytes that end with the first zero. `core.c.CStr` is a view of
such bytes, and `c"text"` (LEX-22) is one of static data. `s.ptr()` gives C the pointer.
`CStr.from_ptr(p)` finds the end of a string that C gives; it is unsafe, because the bytes must be
there and must not change. `alloc.c.CString.new(text)` copies a `str`, puts the zero behind it, and
fails if there is one inside. The pointer of a `CString` is right only as long as the `CString` is
there. A `str` has no zero behind it, so its pointer is no string of C.

**FFI-10.** The trait `core.c.Function` is implemented for every type `extern "c" fn(..)` and for no
other. `c.function_at(p)` makes such a function of an address, for example of one that `dlsym` gave,
and gives `Option.none` for null. `c.address_of(f)` gives the address of a function. Both are safe,
because every call through such a value is unsafe (FFI-4), and its justification covers that a
function of this type is at the address. *Checked by the compiler.*

## 4. Hardware access

**HW-1.** `core.mem.Volatile[T]` is a cell whose `read()` and `write(v)` are volatile accesses. Each one
happens exactly once, with exactly the width of `T`, and is never merged, split, removed or
reordered relative to other volatile accesses and other `io` effects. These accesses have the `io`
effect (EFF-17). `T` is an integer type, or a struct with a bit layout (MEM-36), of 1, 2, 4 or 8
bytes. Volatile accesses are not atomic (CON-20).

**HW-2.** Device memory is reached by making a pointer from an address (UNS-11) and a borrow from the
pointer, inside an unsafe block. The justification states that the address maps registers with
the declared layout and that no other code uses them while the borrow is live. A driver wraps
this in a type that owns the registers, as `Uart` does in [hardware.op](examples/hardware.op).

**HW-3.** Inline assembly (SYN-25) uses the target assembler's syntax. Intel syntax is used on x86.
Each text of the statement is a line of the template. Operands are referred to there as `{0}`, `{1}` and
so on, in the order they are listed.

- An operand's register is a class, such as `in(reg) x`, or an explicit register, such as
  `out("eax") low`. On x86-64 the classes are `reg`, `reg_abcd` and, for floats, `xmm_reg`. On AArch64
  they are `reg`, `vreg` and `vreg_low16`, and the registers are `x0` to `x30` and `v0` to `v31`, or their
  parts, such as `w0` and `d0`. The registers that hold the stack (`rsp` and `rbp`; `sp` and `x29`) cannot
  be operands, nor can `x18`, which some systems keep, and `x19`, which the compiler may need.
- `in(sym) NAME` is no value but the name of a function or a static, as the linker knows it. It may be an
  `@interrupt` function, an unsafe function or a `static var`.
- An operand has an integer type of 8, 16, 32 or 64 bits, a float type or a raw pointer type. What
  `out`, `inout` and `lateout` name is a place, which gets the value. `out` or `lateout` without a
  place says that the assembly overwrites the register.
- `{0}` becomes the register's name for the size of its operand, such as `eax` for a `u32` and
  `rax` for a `u64`. On x86-64, `{0:l}`, `{0:h}`, `{0:x}`, `{0:e}` and `{0:r}` name its parts of 8,
  8, 16, 32 and 64 bits. On AArch64, `{0:x}` and `{0:w}` name 64 and 32 bits of a general register, and
  `{0:v}`, `{0:q}`, `{0:d}`, `{0:s}`, `{0:h}` and `{0:b}` the forms of a vector register. A brace that is
  meant as such is written twice.
- An `out` operand may be written before all inputs have been read, so it shares no register with
  an `in`. A `lateout` operand is written after that.
- `options(..)` may list `pure`, `noio`, `nomem`, `readonly`, `nostack`, `preserves_flags` and
  `noreturn`. Without `pure` or `noio`, the statement has the `io` effect (EFF-5). `pure` needs a result, and
  either `nomem` or `readonly`.
- `noio` says that the instructions communicate with nothing outside the processor and its memory, although they do more than
  give a result: they hold interrupts back, for example. They are neither removed nor moved past other effects, as with `pure`
  they may be. An allocator, which may only have the effect `alloc`, can so be safe against interrupts.
- The assembly must do only what its operands and options allow, and breaking that is
  undefined behaviour (UNS-5).

*Checked by the compiler*, except for the instructions themselves, which the assembler checks when
the program is built.

**HW-4.** Writes to normal memory become visible to a device before a later volatile write when an
`atomic.fence(release)` separates them. An example is a DMA descriptor written before a doorbell
register. On targets where that is not enough, the platform library provides the required
barriers as functions with the `io` effect.

**HW-5.** *Informative.* A freestanding program provides its entry point, its trap handler and, if it
allocates, its global allocator (ATT-8). Everything that runs before the entry point, such as
stack setup, linker scripts and boot code, is outside the language. Opoka can express it with `@naked`,
`@section`, `@align`, inline assembly and bit layouts. `opc` adds a simple start and a simple linker
script, unless the program exports `_start` or brings its own script (docs/TARGETS.md). This project
specifies the language only. It builds no kernel or bootloader.

**HW-6.** `core.arch.has_feature("f")` is `true` if the CPU running the program supports feature `f`, and
the system keeps the registers that `f` needs. The answer is the same for the whole run. The name is a
literal, and one that no CPU known to the compiler has is an error (ATT-10). A feature of another
architecture is not there. In a function or a build compiled with `f`, the answer is known, and is `true`.
Elsewhere it is not known at compile time, so a constant cannot depend on it (CMP-3). The compiler's
interpreter answers `false`: it knows no instructions of a CPU. *Checked by the compiler.*

## 5. Examples

**Example 1: reading through a raw pointer outside an unsafe block.**

```opoka
// rejects: UNS-3
use core.ptr.Ptr;

fn first(p: Ptr[u8]) -> u8 {
    return p.read();
}
```

**Example 2: an empty justification.**

```opoka
// rejects: UNS-2
use core.ptr.Ptr;

fn first(p: Ptr[u8]) -> u8 {
    var b: u8 = 0;
    unsafe("") {
        b = p.read();
    }
    return b;
}
```

**Example 3: an unsafe function without its obligation.**

```opoka
// rejects: UNS-1
use core.ptr.Ptr;

unsafe fn read_at(p: Ptr[u8]) -> u8 {
    var b: u8 = 0;
    unsafe("the caller passes a valid pointer") {
        b = p.read();
    }
    return b;
}
```

**Example 4: relying on an unsafe function's body being unsafe.**

```opoka
// rejects: UNS-4
use core.ptr.Ptr;

unsafe fn read_at(p: Ptr[u8]) -> u8
    safety "p is non-null, aligned and points to an initialised byte"
{
    return p.read();
}
```

**Example 5: the same function, accepted.**

```opoka
// accepts
use core.ptr.Ptr;

unsafe fn read_at(p: Ptr[u8]) -> u8
    safety "p is non-null, aligned and points to an initialised byte"
{
    var b: u8 = 0;
    unsafe("the safety clause of read_at guarantees what read requires") {
        b = p.read();
    }
    return b;
}
```

**Example 6: a foreign function that takes a view.** C cannot receive a view: pass a pointer and a
length.

```opoka
// rejects: FFI-2
extern "c" {
    fn checksum(bytes: Span[u8]) -> u32;
}
```

**Example 7: calling a foreign function outside an unsafe block.**

```opoka
// rejects: FFI-4
extern "c" {
    fn getpid() effects [io] -> i32;
}

fn pid() effects [io] -> i32 {
    return getpid();
}
```

**Example 8: a handler of interrupts as a value.** A call would end with an instruction that only the
processor's own way there can precede.

```opoka
// rejects: ATT-7
@interrupt
fn on_tick() effects [] {
}

fn table() effects [] -> [fn() effects []; 1] {
    return [on_tick];
}
```

**Example 9: its address for the processor's table, accepted.**

```opoka
// accepts
@interrupt
fn on_tick() effects [] {
}

@cfg(arch("x86_64"))
fn address() effects [io] -> u64 {
    var a: u64 = 0;
    unsafe("only the address is taken") {
        asm("lea {0}, [rip + {1}]", out(reg) a, in(sym) on_tick);
    }
    return a;
}
```

**Example 10: a function for some CPUs, called on all of them.**

```opoka
// rejects: UNS-7
@cfg(arch("x86_64"))
@target_feature("avx2")
fn sum_wide(list: Span[u32]) -> u32 {
    return list[0];
}

@cfg(arch("x86_64"))
fn sum(list: Span[u32]) -> u32 {
    return sum_wide(list);
}
```

**Example 11: the program asks first, accepted.**

```opoka
// accepts
use core.arch.has_feature;

@cfg(arch("x86_64"))
@target_feature("avx2")
fn sum_wide(list: Span[u32]) -> u32 {
    return list[0];
}

@cfg(arch("x86_64"))
fn sum(list: Span[u32]) -> u32 {
    if has_feature("avx2") {
        unsafe("the processor has just said that it has AVX2") {
            return sum_wide(list);
        }
    }
    return list[0];
}
```

**Example 12: a variadic function, and what C would convert without a word.**

```opoka
// rejects: FFI-7
use core.c;
use core.ptr.Ptr;

extern "c" {
    fn printf(format: Ptr[u8], ...) effects [io] -> c.Int;
}

fn show(digit: u8) effects [io] {
    unsafe("the format fits the argument") {
        let _ = printf(c"%d\n".ptr(), digit);
    }
}
```

**Example 13: the same, accepted.** The zero at the end of the format is there because it is a C string.

```opoka
// accepts
use core.c;
use core.ptr.Ptr;

extern "c" {
    fn printf(format: Ptr[u8], ...) effects [io] -> c.Int;
}

fn show(digit: u8, name: Ptr[u8]) effects [io] {
    unsafe("the format fits the arguments, and `name` is a string of C") {
        let _ = printf(c"%s: %d of %d\n".ptr(), name, i32.from(digit), 10);
    }
}
```

**Example 14: a function that C calls back, accepted.** What it works on travels as a pointer without a type.

```opoka
// accepts
use core.c;
use core.ptr.Ptr;
use core.ptr.PtrMut;

extern "c" {
    fn visit(
        count: c.Int,
        each: extern "c" fn(c.Int, PtrMut[c.Void]) effects [] -> (),
        data: PtrMut[c.Void],
    ) effects [];
}

extern "c" fn add(n: c.Int, data: PtrMut[c.Void]) effects [] {
    unsafe("`total` below lends its variable to `visit`, which hands the pointer on") {
        let sum: PtrMut[i64] = data.cast[i64]();
        sum.write(sum.read().wrapping_add(i64.from(n)));
    }
}

fn total(count: c.Int) effects [] -> i64 {
    var sum: i64 = 0;
    unsafe("`visit` calls `add` with the pointer that it gets, and keeps neither") {
        visit(count, add, PtrMut.from(&mut sum).cast[c.Void]());
    }
    return sum;
}
```

**Example 15: a table for C that is part of the program, accepted.** Its strings are literals, its functions are
pointers, and the last entry is empty, as C likes to mark an end.

```opoka
// accepts
use core.c;
use core.ptr.Ptr;

@layout(c)
pub struct Command {
    name: Ptr[u8],
    run: Option[extern "c" fn(c.Int) effects [] -> c.Int],
}

unsafe("the only table of commands is a static that nothing changes") impl Sync for Command {
}

extern "c" fn double(x: c.Int) effects [] -> c.Int {
    return x.wrapping_mul(2);
}

static COMMANDS: [Command; 2] = [
    Command(name: c"double".ptr(), run: Option.some(double)),
    Command(name: Ptr.null(), run: Option.none),
];

@export("commands")
pub extern "c" fn commands() effects [] -> Ptr[Command] {
    return Ptr.from(&COMMANDS).cast[Command]();
}
```

**Example 16: a pointer to what is gone when the program runs.**

```opoka
// rejects: CMP-6
use core.ptr.Ptr;

const LIMIT: Ptr[u32] = Ptr.from(&100);
```
