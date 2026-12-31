# Code from elsewhere

How programs in Opoka use libraries in C and in other languages, and how programs in other languages use
libraries in Opoka. The rules of the language are in chapter 11 of the specification, FFI-1 to FFI-10. Why
things are as they are is in `TECHNICAL_DECISIONS.md`, TD-107 to TD-118.

## 1. What works

| With | How | Tested with |
|---|---|---|
| C | `opc bind` makes declarations of a header, and `opc header` a header of a library. Values travel by the rules of the target's C compilers. | random types, signatures and headers, with GCC and Clang (§8); programs with zlib, SQLite, OpenSSL, PCRE2, GLib, cairo and Expat |
| C++ | functions with `extern "C"`, and others by their symbols | a class with methods, and an exception |
| Rust | `extern "C"` and `#[repr(C)]` on its side | a library each way |
| Python | a module in Opoka, through `Python.h` | Python 3.13 |
| Assembly | in the program, or in files that end with `.s` | `tests/native/assembly.op`; `TARGETS.md`, §2 |
| LLVM | its IR, `opc emit --llvm`, for Clang | a program that is optimised together with C |
| the system | `-l NAME` | 171 headers of Ubuntu's libraries become modules |

The tests for C run on x86-64 and on 64-bit ARM, the latter in an emulator. The other rows were tried on x86-64
only. The interpreter calls no foreign functions: `opc run --native` makes machine code, and so does `opc run`
when it is given a library.

## 2. A library in C

Clang must be installed for the first of these commands, and for no other one:

```sh
opc bind zlib.h --effects alloc -o zlib.op
opc run main.op zlib.op -l z
```

```opoka
use core.c;
use core.ptr.PtrMut;
use std.io;
use zlib;

fn main() effects [alloc, io, trap] {
    let text: str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    var out: [u8; 64] = [0; 64];
    var length: zlib.ULongf = 64;
    unsafe("`out` has as many bytes as `length` says, and zlib keeps no pointer") {
        let done: c.Int = zlib.compress(
            PtrMut.from(&mut out).cast[u8](),
            PtrMut.from(&mut length),
            text.as_bytes().ptr(),
            u64.from(text.len()),
        );
        assert(done == zlib.Z_OK);
    }
    io.println(f"{text.len()} bytes became {length}");
}
```

`zlib.op` is an ordinary module: it can be read, checked and kept with the program. It is right for one target,
because headers say different things on different machines; `--target NAME` makes it for another one.

### What a header becomes

| C | Opoka |
|---|---|
| `int`, `long`, `size_t`, `uint8_t`, `char` | `c.Int`, `c.Long`, `usize`, `u8`, `c.Char` |
| `const char *s`, `char *s` | `Ptr[u8]`, `PtrMut[u8]` |
| `void *p` | `PtrMut[c.Void]` |
| `int (*f)(void *)` | `Option[extern "c" fn(PtrMut[c.Void]) effects [..] -> c.Int]`, because it may be null |
| `struct gz_header_s`, `typedef struct { .. } gz_header` | `struct GzHeader` |
| a struct that the header does not describe | a struct that nobody can make, for pointers to it |
| bit-fields | one field with a bit layout, `s.bits.visible` |
| a union or struct without a name | a field `part1`, `part2`, .. |
| `enum` | a type of numbers, and constants |
| `#define Z_OK 0`, `#define NAME "text"` | constants, `Z_OK` and `c"text"` |
| `#define old new`, for a function or a variable | a second declaration with the other name |
| `#define Z_OFF_T long`, for a type | a type with this name |
| `int deflateEnd(..)` | `deflate_end`, with `@link_name("deflateEnd")` |
| `long double` | a struct of which only the size is known |

Names that are words of Opoka get a `_` at the end: `type_`, `self_`.

What has no counterpart is left out, and `opc` says what and why: macros with parameters, functions that take a
`va_list`, and functions whose bodies are in the header, because no library has them. For the last kind,
`--inline FILE.c` writes a function in C for each of them, and the program needs the object file of this one too.
Macros with parameters can be used in the same way, with a small header around them:

```c
#include <sys/wait.h>
static inline int wait_exited(int status) { return WIFEXITED(status); }
static inline int wait_status(int status) { return WEXITSTATUS(status); }
```

```sh
opc bind waits.h --effects none --inline waits.c -o waits.op
cc -O2 -c waits.c
opc run --native main.op waits.op waits.o
```

### Options

| Option | |
|---|---|
| `-I DIR`, `-D NAME=VALUE`, `-U NAME`, `-isystem DIR`, `-std=c17` | as for Clang |
| `--only sqlite3,SQLITE_` | only names that begin so, and what they need |
| `--effects alloc,io` | what the functions may do |
| `--effects sqlite3_close,sqlite3_free=none` | what these functions may do |

No header says what a function does. Without `--effects`, all functions have the effects `alloc, block, io, trap`,
and so has everything that calls them. The effects are a promise like the types of the parameters, and whoever
calls the function in an `unsafe` block vouches for them (FFI-4).

## 3. By hand

For a few functions no header is needed:

```opoka
use core.c;
use core.c.CStr;
use core.ptr.Ptr;
use core.ptr.PtrMut;
use std.io;

extern "c" {
    fn qsort(
        base: PtrMut[c.Void],
        count: usize,
        size: usize,
        compare: extern "c" fn(Ptr[c.Void], Ptr[c.Void]) effects [] -> c.Int,
    ) effects [];

    fn snprintf(out: PtrMut[u8], size: usize, format: Ptr[u8], ...) effects [] -> c.Int;

    fn getenv(name: Ptr[u8]) effects [] -> Ptr[u8];
}

extern "c" fn by_size(a: Ptr[c.Void], b: Ptr[c.Void]) effects [] -> c.Int {
    unsafe("`qsort` gives pointers to two elements") {
        let (x, y): (i32, i32) = (a.cast[i32]().read(), b.cast[i32]().read());
        return x < y ? -1 : (x > y ? 1 : 0);
    }
}

fn main() effects [io, trap] {
    var numbers: [i32; 4] = [30, -7, 12, 4];
    var text: [u8; 32] = [0; 32];
    unsafe("sizes and pointers are those of the arrays, and the arguments are what `format` says") {
        qsort(PtrMut.from(&mut numbers).cast[c.Void](), 4, 4, by_size);
        let _ = snprintf(
            PtrMut.from(&mut text).cast[u8](),
            32,
            c"%d .. %d, %.2f".ptr(),
            numbers[0],
            numbers[3],
            0.5,
        );
        io.println(f"{CStr.from_ptr(Ptr.from(&text).cast[u8]()).to_str() orelse "?"}");
        let home: Ptr[u8] = getenv(c"NO_SUCH_NAME".ptr());
        io.println(f"set: {not home.is_null()}");
    }
}
```

- **Strings.** `c"text"` has the zero that C needs, and `"text"` has none. `CStr` is a view of a string of C, and
  `alloc.c.CString.new(text)` copies a `str` into one that can be handed over (FFI-9).
- **Functions for C to call** are `extern "c" fn`. What C hands back to them, mostly a `void *`, becomes a pointer to
  the program's own data again with `cast`.
- **Variadic functions** take what is written: `i32.from(x)` and `f64.from(x)` where C would enlarge a number
  silently (FFI-7).
- **Values that C fills in** begin as `mem.zeroed()`, or as `S.default()` for a struct that `opc bind` has made.
- **Tables of pointers and functions** can be constants or statics; nothing has to run first (CMP-6).
- **Functions at addresses**, for example from `dlsym`, become callable with `c.function_at(p)` (FFI-10).
  `tests/ffi/zlib/opened.op` opens a library while it runs.
- **`errno`** is a macro for what `__errno_location()` points to. `opc bind errno.h` declares that function and the
  numbers.

## 4. A library in Opoka

What has `@export` is there for others (ATT-6). `opc header` writes the header, for C and for C++:

```opoka
//! Counts words, for programs in C.

use core.c;
use core.c.CStr;
use core.ptr.Ptr;
use core.ptr.PtrMut;

/// Only this library knows what is in it.
pub struct Counter {
    words: usize,
}

/// A new counter, which `counter_free` destroys.
@export("counter_new")
pub extern "c" fn new_counter() effects [alloc, trap] -> PtrMut[Counter] {
    return Box.new(Counter(words: 0)).into_raw();
}

/// Adds the words of a text and returns how many there are now.
@export("counter_add")
pub unsafe extern "c" fn add(counter: PtrMut[Counter], text: Ptr[c.Char]) -> usize
    safety "`counter` comes from `counter_new`, and `text` is a string"
{
    unsafe("the caller promises it") {
        let c: &mut Counter = counter.to_mut();
        for word in (CStr.from_ptr(text.cast[u8]()).to_str() orelse "").split(' ') {
            c.words += word.is_empty() ? 0 : 1;
        }
        return c.words;
    }
}

@export("counter_free")
pub unsafe extern "c" fn free(counter: PtrMut[Counter]) effects []
    safety "`counter` comes from `counter_new` and is not used any more"
{
    unsafe("the caller promises it") {
        let _ = Box.from_raw(counter);
    }
}
```

```sh
opc header counter.op -o counter.h
opc build --archive --release -o libcounter.a counter.op    # or --shared -o libcounter.so
cc main.c libcounter.a
```

`counter.h` has this about the second function:

```c
/**
 * Adds the words of a text and returns how many there are now.
 *
 * Safety: `counter` comes from `counter_new`, and `text` is a string.
 */
size_t counter_add(Counter *counter, const char *text);
```

- A type with a layout of its own, such as `Counter`, is only a name in C. `Box.into_raw` gives its owner's right
  away, and `Box.from_raw` takes it back.
- Structs, unions and enums with `@layout(c)`, `packed`, `tag` or `bits` are described completely. For each struct
  the header has an assertion about its size, so that a C compiler which disagrees says so.
- `Ptr[c.Char]` becomes `const char *`, and `Ptr[u8]` becomes `const uint8_t *`.
- A static can be exported too, `@export("counter_version") pub static VERSION: c.Int = 1;`. It is `const` for C, unless
  it is a `static var`.
- No failure can leave such a function (FFI-5): it returns a number or a null that says so. A trap ends the program.

## 5. C++

C++ and Opoka meet at functions of C. Three things are practical, and `tests/ffi/cpp` shows them:

1. **A few functions with `extern "C"`** in a file in C++. They make and destroy the objects, catch the exceptions,
   and use the templates. Opoka sees pointers to a type without contents.
2. **Symbols of C++.** A method that is no template and not inline can be called by its symbol, as `nm` shows it:
   `@link_name("_ZN5words7Counter3addEPKcm")`. The object is the first argument, a reference is a pointer, and a
   struct whose copies need no code travels as in C.
3. **A header of C++** for a library in Opoka is the one that `opc header` writes.

`opc bind` reads headers of C, also those that C++ can read, and no classes. An exception must not leave a
function that Opoka has called (FFI-8). The program is linked with `-l stdc++`.

## 6. Rust

Both sides use the ABI of C. In Rust: `#[unsafe(no_mangle)] pub extern "C" fn`, `#[repr(C)]` for types, and
`Box::into_raw` for what Opoka shall keep. `tests/ffi/rust` has a library each way.

```sh
rustc --crate-type staticlib -O -o libsums.a sums.rs && opc run main.op libsums.a -l gcc_s
opc build --archive -o libcanvas.a canvas.op && rustc user.rs -L . -l static=canvas
```

| Rust | Opoka |
|---|---|
| `*const T`, `*mut T` | `Ptr[T]`, `PtrMut[T]` |
| `extern "C" fn(i32) -> i32` | `extern "c" fn(i32) -> i32` |
| `Option<extern "C" fn(i32)>`, `Option<&T>` | `Option[extern "c" fn(i32)]`, `Ptr[T]` |
| `#[repr(C)] struct`, `union`, `enum` | `@layout(c)` |
| `#[repr(u8)] enum` | `@layout(tag(u8)) enum` |
| `#[repr(C, packed)] struct` | `@layout(packed) struct` |

A panic must not leave a function that Opoka has called; since Rust 1.81 `extern "C"` ends the program then.

## 7. LLVM and its tools

`opc emit --llvm --release --object FILE` prints LLVM IR that Clang 16 and later take. So whatever works on IR
works on Opoka. Clang optimises it together with C, and calls between the two languages can disappear:

```sh
opc emit --llvm --release --object mix.op > mix.ll
clang -O2 -flto -fuse-ld=lld main.c mix.ll
```

`opc build --backend llvm` does the same without the C, and `--object` makes object files that every linker takes.

## 8. How it is tested

Whoever writes such a compiler believes to know what C does. So nothing here rests on that:

- `tests/tools/abi.py` makes random types and signatures, and one program of each in both languages. Sizes,
  alignments and every value that travels, in both directions and through pointers to functions, are compared.
- `tests/tools/headers.py` makes random headers with structs, unions, bit-fields, packed and aligned types,
  arrays, enums, macros and functions. It compares every field and constant of what `opc bind` says about them, and
  goes the way back: `opc header` makes a header of that, which a program in C uses.
- Both run with GCC and with Clang, as Cranelift makes the code, optimised, and with LLVM, for x86-64 and ARM.
- Before `opc bind` writes a module, it compares the size, the alignment and the fields of each type with what
  Clang says. If this compiler had another opinion, there would be no module.
- `compiler/crates/opoka-driver/tests/foreign.rs` runs the programs of `tests/ffi`.

The numbers of the last runs are in `PROJECT_STATUS.md`.

GCC and Clang do not agree about everything. Clang 18 leaves a register empty behind a number of 128 bits that did
not fit, and it does not count bit-fields without a name when it chooses registers for a struct. Opoka does what the
ABI says there, and so does GCC.

## 9. What does not work

- `va_list`, and functions in Opoka with a variable number of arguments (TD-109). A few lines of C can stand between.
- `long double` and `_Complex` have no type. A struct with a `long double` in it can be handed on through pointers.
- Macros with parameters have no types, and so no declarations. §2 shows how they can be used.
- `opc bind` reads no classes, templates or namespaces of C++ and no Objective-C.
- On x86-64, a value that is aligned to more than 16 bytes cannot be a parameter. A pointer to it can.
- `longjmp`, exceptions and panics must not pass through functions of Opoka (FFI-8).
- Vectors of processors (`__m128`) have no type yet.
- Machine code for macOS does not exist yet, and so nothing here was tried there. On Windows, values were compared with Clang's code only (`tests/ffi/values`).
