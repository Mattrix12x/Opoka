# 04. Types

*Draft 0.1. Normative.*

Opoka's type system is static, nominal for declared types and checked at definitions. A program
that type-checks never meets a type error later, whether at instantiation of a generic, at run
time, or in a different build mode (P10, P13). Ownership and borrowing are in chapter 05,
effects in chapter 06 and failures in chapter 07. This chapter gives the types they apply to.

## 1. Types and their properties

**TYP-1.** Every type has a size and an alignment, both known at compile time. The one exception is
a trait object type `dyn Trait`, which exists only behind a borrow or a pointer (TYP-41). Every
type also has these properties:

- **Copy**: whether using a value copies it instead of moving it (TYP-27).
- **Escapable**: whether a value may outlive the expression that produced it (TYP-28). A type
  that is not escapable is a **ref type**.
- **Linear**: whether a value must be consumed explicitly (TYP-31).
- **Send** and **Sync**: whether it may cross or be shared between threads (chapter 08).

**TYP-2.** Structs, enums, unions and traits are nominal: two declarations are different types even
when their contents agree. Tuples, arrays, borrows, views and function types are structural. A type
alias (SYN-8) is the type it names, which cannot be itself.

**TYP-3.** No value changes type implicitly. These are the only exceptions, called coercions:

1. An expression of type `never` may be used at any type.
2. `&mut T` may be used where `&T` is expected. This is a shared reborrow.
3. Unsizing: `&T` to `&dyn Tr`, `&mut T` to `&mut dyn Tr` and `Box[T]` to `Box[dyn Tr]`, when
   `T` implements `Tr`. Also a borrowed closure `&C` to `&fn(..)`, when `C` implements the
   matching function trait (TYP-40).
4. `static T` may be used where `T` is expected, and a `T` that borrows nothing where `static T` is
   expected (TYP-29).
5. The receiver of a method call is borrowed or dereferenced as the method requires (TYP-48).
6. A borrow of boxes and borrows may be used where `&T` is expected, if `T` is what they lead to: `&Box[T]`,
   `&mut Box[T]`, `&&T`. `&mut Box[T]` may also be used where `&mut T` is. This borrows what is there, like `&**b`.
7. A value whose type implements `Format` may be used where the parts of an f-string are expected
   (`core.fmt.Args`), so that `io.println("done")` and `io.println(count)` are right: `x` stands for `f"{x}"`.
   A choice `c ? a : b` is one value here, so both of its values have the same type. A literal with `{` or `}` in it may
   not, because it is meant as an f-string.
8. A function pointer or borrowed closure whose effects are a subset of the expected type's
   effects may be used at that type (chapter 06).

Coercions apply only where a type is expected: arguments, initialisers with an annotation, assigned
values and returned values. Numeric types never convert implicitly (TYP-45).

**TYP-4.** Evaluation order is fixed. Operands are evaluated left to right. A call evaluates the
callee, then the receiver, then the arguments left to right, and then calls. `and`, `or`, `?:`,
`orelse` and `catch` evaluate their right side only when needed. An assignment evaluates its right
side first and then the place on the left; it destroys the old value and stores the new one. The C
rule of unspecified order does not exist in Opoka (P14).

## 2. Primitive types

**TYP-5.** The integer types are `i8`, `i16`, `i32`, `i64`, `i128`, `isize` and `u8`, `u16`, `u32`,
`u64`, `u128`, `usize`. There are also the arbitrary-width types `iN` and `uN` for N from 1 to 128,
as in `u9` and `u40`. Signed integers are two's complement. `isize` and `usize` have the target's
pointer width, which is 32 or 64 bits and implementation-defined. An `iN` or `uN` value occupies
the smallest of 1, 2, 4, 8 or 16 bytes that holds N bits, except inside a bit layout, where it
occupies exactly N bits (chapter 05).

**TYP-6.** Integer arithmetic either gives the mathematically correct result or traps, in every
build mode:

- `+`, `-` and `*` trap when the result does not fit the type.
- `/` and `%` trap when the divisor is zero, and when a signed `MIN` is divided by `-1`. Signed
  `/` rounds toward zero, and `%` takes the sign of the dividend, as in C, Rust, Go, Java and
  Swift. Python's floor division is a different operation, `div_floor`.
- `<<` and `>>` trap when the shift amount is negative or not less than the bit width. `>>` is
  arithmetic for signed types and logical for unsigned ones.
- Both operands of a binary arithmetic or bitwise operator have the same type, and so does the
  result. A shift gives the type of its left operand, and the amount can be of any integer type.
- Unary `-` on a signed `MIN` traps, and unary `-` is not defined for unsigned types. `~` inverts
  every bit.
- An operation on integer literals alone, such as `4 * 1024` or `(1 << 12) - 1`, is calculated by the
  compiler. One that would trap is an error.

Overflow behaviour is never build-dependent: a debug build and a release build of the same program
compute the same results or trap at the same points (P10).

**TYP-7.** Other arithmetic behaviour is chosen by method, never by build mode:

- `wrapping_add` and the other `wrapping_` methods wrap modulo 2^N.
- `checked_add` and the other `checked_` methods return `Option[T]`.
- `saturating_` methods clamp to the type's range.
- `overflowing_` methods return the wrapped value and a `bool`.

The library defines the full set for each operator, along with `MIN`, `MAX`, `BITS`, `abs`,
`unsigned_abs`, `count_ones` and similar.

**TYP-8.** `f32` and `f64` are IEEE 754 binary32 and binary64. Arithmetic rounds to nearest, ties to
even, and never traps. NaN compares unequal to every value, itself included, so floats implement
`PartialEq` and `PartialOrd` but not `Eq` or `Ord` (TYP-37). `total_cmp` gives the IEEE total
order. `%` on floats is the remainder of division truncated toward zero, which is C's `fmod`.

**TYP-9.** `bool` has the values `true` and `false`. `and`, `or` and `not` take and return `bool`, and
`and` and `or` short-circuit. `bool` supports `==` and `!=` only: no arithmetic, bitwise operators
or ordering.

**TYP-10.** `char` is a Unicode scalar value: 0 to 0xD7FF or 0xE000 to 0x10FFFF, stored in 4 bytes.
`u32.from(c)` gives its code point and `char.try_from(n)` checks one. Characters are ordered by code
point and support no arithmetic.

**TYP-11.** `()` is the unit type, with the single value `()`. `never` is the empty type: an
expression of type `never` does not produce a value. `return`, `fail`, `break`, `continue`, a call
to a function returning `never`, and `trap("message")` all have type `never`.

**TYP-12.** Literals:

- An integer literal without a suffix takes the type that its position expects: from an
  annotation, a parameter, a field, or the other operand of a binary operator. If nothing
  expects a type, it is `i64`. The value must fit the type.
- A byte literal such as `b'a'` is an integer literal of type `u8`.
- A float literal is likewise `f32` or `f64`, defaulting to `f64`.
- Character literals are `char`, string literals `static str`, byte-string literals
  `static Span[u8]`, and `true` and `false` are `bool`.

## 3. Compound types

**TYP-13.** A tuple type `(T1, ..., Tn)` has n of at least 2 elements, accessed as `.0` to `.n-1`.
`()` is the empty tuple. A tuple is Copy if every element is Copy, a ref type if any element is a ref
type, and linear if any element is linear. The same holds for arrays.

**TYP-14.** An array type `[T; N]` holds exactly N values of T inline, where N is a compile-time
`usize`. An array is a value: assigning or passing one copies or moves its elements. `a[i]` takes a
`usize` index and traps when `i >= N`. For an index that is a literal, the compiler decides that at once,
and one that is too large is an error. `[x; N]` repeats a Copy value or a constant, and `[a, b, c]`
lists the elements. `a[i..j]` is a view of a part, the same as `a.span()[i..j]`.

**TYP-15.** A struct type has named fields in declaration order. A value is constructed by naming
every field (SYN-35). Fields are accessed with `.name`. A field may be read or written only where
the field is visible (chapter 09).

**TYP-16.** An enum type is a tagged union of its variants. A value is constructed as
`Enum.variant(payload)`, or `Enum.variant` for a variant without a payload. A value can be inspected
only by pattern matching (SYN-19). The tag's size and representation are unspecified unless a
layout attribute fixes them (chapter 05).

**TYP-17.** A union type overlays its fields in the same storage, without a tag. Every field type must
be Copy and have no `Drop` implementation. A union value is constructed by naming exactly one field.
Writing a field is safe. Reading a field is allowed only in unsafe code, because the bytes may hold
a different field (chapter 11).

**TYP-18.** Views give access to a contiguous sequence without owning it:

- `Span[T]` is a shared view of `T` values.
- `SpanMut[T]` is an exclusive view.
- `str` is a shared view of bytes that are valid UTF-8.

A view is a pointer and a length. `v[i]` is a place of type `T` and traps when `i >= v.len()`. With
a range, `v[a..b]` is a sub-view, and it traps unless `a <= b <= v.len()`. Slicing a `str` also traps
if a bound is not on a character boundary. Views are ref types (TYP-28).

**TYP-19.** `&T` is a shared borrow and `&mut T` an exclusive borrow of a place of type `T`
(chapter 05). In safe code a borrow is never null, dangling or misaligned. `*r` is the place a
borrow refers to. `&T` is Copy and `&mut T` is not. Both are ref types.

**TYP-20.** A function pointer type `fn(T1, ..) fails E effects [..] -> R` is the type of a named
function, or of a closure that captures nothing. The `fails` clause and the effects are part of the
type. Function pointers are Copy and escapable. `extern "c" fn(T1, ..) effects [..] -> R` is the type
of a function with the C calling convention (chapter 11), which cannot fail.

## 4. Types the language depends on

These library types have meaning in the language itself. The library defines the rest of their
interface.

**TYP-21.** `Option[T]`, with variants `some(T)` and `none`, is the type of a value that may be
absent. `orelse` unwraps it (chapter 07). `Option[&T]`, `Option[&mut T]`, `Option[Box[T]]` and
`Option` of a view have the same size as the type they wrap, because the absent value is
represented as a null pointer.

**TYP-22.** `Result[T, E]`, with variants `ok(T)` and `err(E)`, stores the outcome of a failing call
as a value. `Result.catching(f)` produces one from a closure (chapter 07). A function does not return
`Result` to signal failure; its `fails` clause does that.

**TYP-23.** `Box[T, A]`, `Vec[T, A]` and `String` own heap memory obtained from an allocator `A`,
which defaults to `Global` (chapter 05). Their element types must be escapable.

**TYP-24.** An f-string has type `fmt.Args[E]` (LEX-17). That is a ref type, and it depends on every
interpolated operand. Values that implement `Format` may be interpolated. `E` is the union of the
effects of the `Format` implementations used for its operands (chapter 06). Writing the value
somewhere has those effects and no others, so formatting integers into a fixed buffer can be done
with `effects []`. What stands behind a colon, as in `{x:>8}`, is one of the forms of `core.fmt`. *Checked by the compiler.*

**TYP-25.** `Atomic[T]` is defined for the integer types, `bool`, `Ptr[T]` and `PtrMut[T]`. Its
operations name a memory ordering (chapter 08).

`Simd[T, N]` of `core.simd` is a vector of N lanes, where T is an integer or float type. The arithmetic operators, and for
integers the bitwise ones, apply lane by lane, with the rules of TYP-6 for each lane. The count of a shift is one number for all lanes. A comparison
gives one `bool`, as for every type: `a == b` says whether all lanes are the same. The methods `less`, `at_most` and `same` give a `Mask[N]`, with an answer for
each lane, and `mask.choose(a, b)` takes the lanes of `a` where the answer is yes and those of `b` elsewhere. Which instructions of the processor are
used for this changes no result.

**TYP-26.** `Ptr[T]` and `PtrMut[T]` are raw pointers. They are Copy and escapable, and they may be
null, dangling or misaligned. Creating, copying and comparing them is safe. Reading or writing
through them, and offsetting them, is unsafe (chapter 11).

## 5. Copy, escapability and generic parameters

**TYP-27.** These types are Copy:

- the primitive types;
- shared borrows `&T`, `static T` where `T` is Copy (TYP-29), function pointers, `Ptr[T]` and `PtrMut[T]`;
- `Span[T]` and `str`;
- tuples and arrays of Copy types;
- structs, enums and unions that derive `Copy` (TYP-39).

A type may derive `Copy` only if all its fields are Copy, it has no `Drop` implementation
and it is not linear. Using a Copy value copies its bits. Using any other value moves it
(chapter 05).

**TYP-28.** The ref types are these:

- borrows `&T` and `&mut T`;
- the views `Span[T]`, `SpanMut[T]` and `str`;
- `fmt.Args`;
- borrowed closure types `&fn(..)`, and closures that capture a borrow. `&fn(..)` is a type of its own
  for anything that can be called in this way, and not a borrow of a function pointer;
- types declared `ref struct` or `ref enum`, also with `linear` after `ref` (TYP-31);
- a generic type instantiated with a ref type for one of its `ref` parameters (TYP-30);
- tuples and arrays with a ref element.

Every other type is escapable. A value of a ref type depends on the places it borrows, and
chapter 05 limits where it may be stored and how long it may live. A `ref struct` or `ref enum` may
have fields of ref types. Any other struct or enum may not.

**TYP-29.** For a ref type `T`, `static T` is the type of the `T` values that borrow only static data.
These include string and byte-string literals, borrows of immutable statics, and the result of
`Box.leak`. Where `static T` is expected, these are too: a borrow or view of a part of an immutable static, or
of what is behind such a value; the result of a function whose dependence clause names only arguments
that are such values; and a tuple, an array, a `ref struct` or a `ref enum` made of them. What is made from an
exclusive borrow is not, because the borrow can be used again.
A `static T` value depends on nothing that can end, so `static T` is escapable: it may
be stored in any field, returned without a dependence clause and sent between threads when `T` is
`Sync` (chapter 08). `static T` coerces to `T` (TYP-3). Writing `static T` for an escapable `T` is
an error. For a type parameter `T` that takes ref types it is not one: `static T` then stands for
every type that `T` may be, escapable types included, but without a borrow of anything that can end.
*Checked by the compiler.*

What is `static` as a whole is so in its parts: `static (str, u32)` is `(static str, u32)`, and `static Vec[str]` is
`Vec[static str]`. An iterator over static data gives `static` elements, and a variable, a loop or a `match` whose
value lasts gets the `static` type by itself. A value whose type says `static` in more places can stand for one that says
it in fewer: a `Vec[static str]` is a `Vec[str]`, except behind an exclusive borrow, through which something shorter could be
stored. In a comparison and in a choice, one side may say more than the other. The `static &mut T` that a call
returns, as `Box.leak` does, can be used as a `static &T` at once; one that has a name cannot. `static T` is `Copy` only if `T` is.

Rationale: Rust writes this `&'static T` and needs a lifetime parameter to say it. Opoka has no
lifetime parameters, and the one lifetime that is not tied to a parameter, the whole program, is a
type modifier instead.

**TYP-30.** By default a type parameter may be instantiated only with escapable, non-linear types.
Two modifiers widen that:

- `ref T` may also be instantiated with a ref type.
- `linear T` may also be instantiated with a linear type.

Both may be written, each at most once: `[ref linear T]`. In a generic body, a value of a `ref`
parameter type is tracked as a ref value, and a value of a `linear` parameter type must be
consumed. A generic struct or enum is a ref type when a `ref` parameter is instantiated with a ref
type, and linear when a `linear` parameter is instantiated with a linear type. For example, `Option` is declared
`enum Option[ref linear T]`. That makes `Option[&u8]` a ref type and `Option[Frame]` linear, while
`Option[u32]` is an ordinary Copy type. An `impl` is for the types that its own parameters take:
`impl[T] Option[T]` would say nothing about `Option[&u8]`. *Checked by the compiler.*

A type parameter of a *function* that has a callable among its bounds, `Fn(..)`, `FnMut(..)` or
`FnOnce(..)` (TYP-40), takes ref types without the word `ref`, and canonical form omits the word there
(CAN-10). The parameters of structs, enums, traits and impls need it as always. A function that keeps
its callable, instead of only calling it, gives it the type `static F`:

```
fn each[F: FnMut(u32)](values: Span[u32], f: &mut F);
fn later[F: Fn()](all: &mut Vec[Box[dyn Action]], f: static F) effects [alloc, trap];
```

`each` takes closures that borrow. `later` puts its closure into a box, so it takes only those that
do not. *Checked by the compiler.*

Rationale: most closures that a function gets borrow something, and that `ref` is missing would only
be found by the first caller that has such a closure. A function that keeps its callable and does not
say `static` is refused itself.

The type that implements a trait may be a ref type or linear without being declared so. A default
method that takes `self` by value is the exception: it may lose its receiver, so a linear type has to
provide that method itself.

## 6. Linear types

**TYP-31.** A type declared `linear struct` or `linear enum` is linear, and so is a tuple, an array or a
closure with a linear part and a generic type with a linear argument (TYP-30). A struct or enum with a
field of a linear type is declared `linear` itself. A type that also holds a borrow or a view is
declared `ref linear struct` or `ref linear enum`, in this order.

A linear value is never dropped implicitly and is never Copy. It must be **consumed**
exactly once on every path that does not trap. It is consumed when it is moved into a call,
returned, stored in a place that takes ownership of it, or destructured by a pattern. Only code
that can see every field may destructure it, which is normally the defining module (chapter 09).
A linear type cannot implement `Drop`. *Checked by the compiler.*

A linear type turns a protocol into a type rule. In [ownership.op](examples/ownership.op), a
`Frame` can only be disposed of by handing it back to the allocator that made it.

**TYP-32.** A linear value that is live and unconsumed at a `return`, a `fail`, a `break` or
`continue` that leaves its scope, or a `try` that may propagate, is an error. This applies to
propagation exactly as to explicit returns. A trap is exempt: the program ends (chapter 07).
`core.mem.forget` discards a linear value only in unsafe code. *Checked by the compiler.*

## 7. Traits

**TYP-33.** A trait declares methods, associated types and associated constants. A method may have
a default body. An associated type may have bounds, and the modifiers `ref` and `linear`, which
mean what they mean for a type parameter (TYP-30): an implementation may set `type ref Item;` to a
ref type, and `type Item;` only to an escapable, non-linear one. `trait A: B + C` makes `B` and `C`
**supertraits**: every implementation of `A` requires implementations of `B` and `C`. No trait is
a supertrait of itself.

**TYP-34.** `impl Tr for Ty { .. }` implements trait `Tr` for type `Ty`. It must provide every member
that has no default. `impl Ty { .. }` defines **inherent** methods and constants of `Ty`. An impl
may be generic, as in `impl[T: Format] Format for Wrapper[T]`. Each of its parameters occurs in `Ty` or in the
arguments of `Tr`, or follows from them by a bound, as `T` does in `impl[ref I: Iterator, T, I.Item = T] Sum for All[I]`:
nothing else says what it is.

A method of an impl has the parameters and the result that the trait declares. It may have fewer
effects, and its dependence clauses may name less than those of the trait, but never more: a caller
that knows only the trait relies on what the trait says. *Checked by the compiler.*

**TYP-35.** Coherence:

- An implementation of `Tr` for `Ty` may be written only in the package that defines `Tr` or the
  package that defines `Ty`. A borrow `&Ty` or `&mut Ty` belongs to the package of `Ty` here.
- No two implementations may apply to the same type. Two that differ only in their bounds are apart if
  one of them needs a trait that the type of the other does not implement. Whether it does is known,
  because of the first rule.
- There is no specialization.

So for any trait and type there is at most one implementation, and which one it is never depends
on what else is compiled. *Checked by the compiler.*

**TYP-53.** A list of type parameters can also say what an associated type of a parameter has to be, behind
that parameter:

- `I.Item: Ord` asks for traits, like the bounds of a parameter;
- `I.Item = u32` asks for one type. If the type is a parameter that nothing else determines, as in
  `[ref I: Iterator, T: Number, I.Item = T]`, the argument for `I` determines it.

`I` is a parameter of the same declaration or of the one around it, or `Self` in a trait. For one associated
type, `=` is written at most once, and not in a circle. *Checked by the compiler.*

```opoka
// accepts
fn total[ref I: Iterator, I.Item = u32](values: I) effects [trap, I] -> u32 {
    var rest: I = values;
    var sum: u32 = 0;
    for x in &mut rest {
        sum += x;
    }
    return sum;
}
```

```opoka
// rejects: TYP-53
fn total[ref I: Iterator, I.Item = u32](values: I) effects [trap, I] -> usize {
    return values.count();
}

fn letters() -> usize {
    return total("abc".chars());
}
```

**TYP-54.** On two values of the same type parameter, or of an associated type, that has the bound `Number`
of `core.num`, the operators `+`, `-`, `*`, `/` and `%` call its methods `plus`, `minus`, `times`,
`divided` and `remainder`. All integers and floats implement `Number`, and `T.ZERO` and `T.ONE` are the numbers that
a generic function needs most. `Integer` stands for the integers alone. On all other types that are not numbers, these
operators are errors (TYP-38). *Checked by the compiler.*

Rationale: without this rule, a function such as `gcd` or a sum has to be written once for each kind of number. It
does not let a type define what `+` means: `a + b` is a calculation with numbers wherever it stands.

**TYP-36.** Arguments meet the bounds of their parameters wherever they are written, in the name of a type as in a
call: `Vec[u8, u8]` is an error, because `u8` is no `Allocator`. Generics are checked at their definition. A generic body may use only what its bounds
provide, and it is type-checked once, against those bounds. Instantiating it with arguments that
satisfy the bounds never produces a type error. There are two exceptions. One is a compile-time evaluation
failure in a constant argument expression, such as `[u8; {N - 1}]` with `N = 0`. That is reported
at the instantiation with both locations (chapter 10). The other is a function that calls itself with a larger type each time,
as `f[T]` that calls `f[(T, T)]`: it would need code without end, as would a struct that
has itself inside with a larger type, and is refused when a type has more than 100 levels or 10,000 parts. Generic code is compiled by
monomorphization: each instantiation is compiled separately, with no boxing and no dynamic
dispatch.

Rationale: C++ templates and Zig's `comptime` report errors inside a generic body only when it is
instantiated, far from the code that caused them (docs/RESEARCH.md §2.2, §2.4). Checking at the definition
keeps each error next to its cause (P6).

**TYP-37.** These traits have meaning in the language:

| Trait | Meaning |
|---|---|
| `Copy` | values are copied instead of moved (TYP-27) |
| `Clone` | `x.clone()` makes an explicit duplicate |
| `Drop` | `drop(&mut self)` runs when an owned value is destroyed (chapter 05) |
| `PartialEq`, `Eq` | `==` and `!=`. `Eq` adds that every value equals itself |
| `PartialOrd`, `Ord` | `<`, `<=`, `>`, `>=`. `Ord` adds a total order |
| `Hash` | hashing consistent with `Eq` |
| `Format` | interpolation in f-strings (TYP-24) |
| `Default` | `T.default()`: 0, `false`, a null pointer or something empty |
| `Send`, `Sync` | crossing threads and sharing between them (chapter 08) |
| `Number` | `+`, `-`, `*`, `/` and `%` on values of a type parameter (TYP-54) |
| `Allocator` | a source of memory (chapter 05) |
| `Fn`, `FnMut`, `FnOnce` | calling a value (TYP-40) |
| `core.c.Function` | pointers to functions of C (FFI-10) |
| `Iterator`, `IntoIterator` | the elements of a `for` loop (TYP-51) |

`Copy`, `Send`, `Sync` and `core.c.Function` have no methods. They are implemented by the compiler
for the types that qualify, and a program cannot implement them except through `unsafe("..") impl`
for `Send` and `Sync` (chapter 11).

**TYP-38.** `==` and `!=` call `PartialEq`, and the ordering operators call `PartialOrd`. Both
operands must have the same type. The arithmetic, bitwise and shift operators are defined only for
the integer and float types and for `Simd`, with no user-defined operator implementations in
version 0.1. Calls to user code stay visible as method calls (P7).

Indexing `x[i]` is defined for arrays and views, and for types that implement `core.ops.Index`
or `core.ops.IndexMut`. Those traits have one method each:
`fn at(&self, i: usize) -> &Self.Item in self` and
`fn at_mut(&mut self, i: usize) -> &mut Self.Item in self`. `x[i]` is the place that method returns,
and it traps when `i` is out of bounds. Range indexing works the same way through `IndexRange`.
The library's `Vec` and `String` implement these traits.

Dereferencing `*x` is defined for borrows and `Box`, and for types that implement
`core.ops.Deref` or `core.ops.DerefMut`. Those traits have
`fn target(&self) -> &Self.Target in self` and
`fn target_mut(&mut self) -> &mut Self.Target in self`. `*x` is the place the method returns. Guards
and shared pointers such as `MutexGuard`, `Rc` and `Arc` implement them. Indexing and dereferencing
are the only user-definable operators in version 0.1.

**TYP-39.** `@derive(..)` implements traits from this closed list: `PartialEq`, `Eq`, `PartialOrd`,
`Ord`, `Hash`, `Clone`, `Copy`, `Format`, `Default`, and `Encode` and `Decode` of `alloc.codec`, which have to be
imported (ATT-16). Each is named once, and nothing else can be derived. A derived implementation compares, hashes,
clones or formats field by field, in declaration order. A derived order is lexicographic over the
fields. For an enum, variants are ordered first, in declaration order. Deriving requires every
field to implement the trait. `Default` cannot be derived for an enum, because no variant is the
obvious one. A union can derive only `Copy`, and with it `Clone` and `Default`, because nothing says
which of its fields has a value: a clone is a copy of its bytes, and in the default all bytes are 0.
*Checked by the compiler.*

**TYP-40.** `Fn`, `FnMut` and `FnOnce` are written with a call signature:
`F: Fn(i32, i32) fails E effects [alloc] -> i32`. The result type in a bound is a path type.

- `FnOnce` may be called once, and the call consumes the value.
- `FnMut` may be called repeatedly through `&mut`.
- `Fn` may be called through `&`.

A closure implements the traits its body allows. It implements `Fn` if it only reads its
captures, `FnMut` if it modifies them, and only `FnOnce` if it moves one out. Every closure
implements `FnOnce`, and `Fn` implies `FnMut`. Named functions and function pointers implement all
three. The effects of a closure body are part of its traits, so a bound with `effects [E]` admits
closures whose effects are within `E` (chapter 06).

## 8. Trait objects

**TYP-41.** `dyn Tr` is the type of a value of some type that implements `Tr`, known only at run time.
It exists only behind a borrow or an owning pointer: `&dyn Tr`, `&mut dyn Tr`, `Box[dyn Tr]`. Calls
dispatch through a table of functions. Extra bounds may only be `Send` and `Sync`:
`dyn Tr + Send`. A trait can be used as `dyn Tr` only if no method has generic parameters, every
method has a receiver, and `Self` appears only as the receiver. `Fn`, `FnMut` and `FnOnce` cannot in version 0.1: `&fn(u32) -> u32`
borrows any closure (TYP-20), and a trait with a method of its own keeps one. *Checked by the compiler.*

A value of type `dyn Tr` is never moved or copied, and no variable, field, element, parameter or
result has that type. It can be the argument of `Box`, `Ptr` and `PtrMut`, and of no other type
parameter, so generic code always knows the size of its values. *Checked by the compiler.*

A `Box[dyn Tr]` does not show what is in it, so it can be made only of a value that borrows nothing. A
`&dyn Tr` is a borrow, and what the value behind it borrows belongs to its dependence (MEM-17).
*Checked by the compiler.*

**TYP-42.** Dynamic dispatch is never implicit. A call through `dyn` happens only on a value whose
type is written `dyn`. Every other call is resolved at compile time.

## 9. Conversions

**TYP-43.** There are no casts. Conversions between numeric types and characters are associated
functions of the target type:

| Function | Exists when | Result |
|---|---|---|
| `T.from(x)` | every value of the source type is exactly representable in `T` | the same value |
| `T.try_from(x)` | integer or `char` source | `Option[T]`: none if not representable |
| `T.truncate(x)` | integer source and target | the low bits of `x` |
| `T.saturate(x)` | integer or float source, integer target | `x` clamped to `T`'s range. A float rounds toward zero and NaN gives 0 |
| `T.try_truncate(x)` | float source, integer target | `Option[T]`: rounds toward zero; none if NaN or out of range |
| `T.round_from(x)` | integer or float source, float target | the nearest value, ties to even |

**TYP-44.** `T.from` is defined from `uN` to `uM` and `iN` to `iM` when M ≥ N, and from `uN` to `iM`
when M > N. It is also defined from `u8` to `char`, from `char` to `u32`, and from `bool` to any
integer type (0 or 1). Between integers and floats, it is defined when the float's significand
holds every value of the integer type: `u8` to `f32`, or `i32` to `f64`. It is also defined from
`f32` to `f64`. Because pointer width is 32 or 64 bits (TYP-5), `usize.from(u32)` and
`u64.from(usize)` are defined, but `usize.from(u64)` is not.

**TYP-45.** No numeric conversion is implicit, and the operands of a binary operator must have the
same type. `x + y` with `x: u8` and `y: u32` is an error, and its hint is `u32.from(x) + y`.

## 10. Inference and method resolution

**TYP-46.** Inference is local and forward-only. The type of a `let` or `var` binding is determined by
its annotation or, without one, by its initialiser alone. Later statements never influence it.
Within one expression, types flow between operands, and from an expected type into arguments and
literals. A binding whose initialiser does not determine its type needs an annotation, as in
`let v: Vec[u8] = Vec.new();`. *Checked by the compiler.*

Rationale: forward-only inference means that the type of every name can be read from the code
above it. A model generating code front to back can know each type as it writes. It also keeps
type errors at the statement that caused them (P4, P5).

**TYP-47.** A generic call's arguments are inferred from the argument types and the expected result
type. When they cannot be determined, they are written explicitly: `Vec[u8].new()`,
`channel[u32](16)`. Each argument is of the kind of its parameter: a type, or a number for `const N`, or an
effect parameter for `effect E` (EFF-8). The same holds for a generic function that is used as a value: `let f: fn(u32) -> u32 = same[u32];`.
*Checked by the compiler.*

**TYP-48.** `x.m(args)` is resolved in these steps:

- First the inherent methods of `x`'s type are searched, then the methods of traits that are in
  scope (chapter 09). An inherent method that is private to another module (MOD-11) is passed over if there is another one behind it: what a
  library keeps private does not hide the methods of the value in an `Arc`. Two applicable trait methods with the same name are an error, and
  `Trait.m(x, args)` selects one.
- If there is none, a `Vec` and an array are looked at through `x.span()` and then `x.span_mut()`, a
  `SpanMut` through `x.as_span()`, and a `String` through `x.as_str()`. So `v.iter()` means
  `v.span().iter()`, and `v.swap(0, 1)` means `v.span_mut().swap(0, 1)`.
- The receiver is then adapted to the method: `x` is borrowed (`&x` or `&mut x`), or a borrow is
  dereferenced, as the method's receiver parameter requires.
- If there is no such method and `x` has a field `m` that can be called, the call goes to what the field holds. Parentheses change nothing:
  `(x.m)(args)` is the same call, so a method hides a field with its name there. `let f = x.m; f(args)` always takes the field.

Field access `x.f` and indexing `x[i]` dereference borrows, `Box` and `Deref` types (TYP-38) in the
same way, and pass over private fields in the same way. These, and the source of a `for` loop (TYP-51), are the only places where a borrow or a view is
created or a borrow dereferenced without being written. An argument is never viewed or borrowed by itself.

## 11. Patterns

**TYP-49.** A pattern has the type of the value it matches. Matching an owned value moves or copies
its parts into the bindings. Matching through a borrow binds borrows of the parts: when matching
`shape: &Shape`, the binding `radius` in `Shape.circle(radius, ..)` has type `&u32`. Matching
through `&mut` binds exclusive borrows. There is no syntax for choosing binding modes.

**TYP-50.** The arms of a `match` must cover every value of the scrutinee's type. Guards are assumed
to fail when checking coverage. An arm that can never match because earlier arms cover it is an
error. The pattern of a `let` must be irrefutable, and the variable of a `for` loop too. The pattern behind `is` must
not be. *Checked by
the compiler.*

## 12. Iteration

**TYP-51.** `for p in e { .. }` evaluates `e` once and runs its body once for each element:

| Type of `e` | Elements |
|---|---|
| `Range[T]`, written `a..b` or `a..=b`, for an integer type `T` | the values from `a` up to, or up to and including, `b`. None if there are none |
| `Span[T]` | `&T` for each element, in index order |
| `SpanMut[T]` | `&mut T` for each element, in index order |
| a type that implements `Iterator` | what `next` returns, until it returns `Option.none` |
| `&Vec[T]`, `&[T; N]` | `&T` for each element, in index order |
| `&mut Vec[T]`, `&mut [T; N]` | `&mut T` for each element, in index order |
| a type that implements `IntoIterator`, such as `Vec[T]`, `[T; N]` or `&HashMap[K, V]` | what the iterator that `into_iter` makes of it returns |

`e` is moved or copied into the loop. To go on using an iterator after a loop, iterate over `&mut it`.
So `for x in v` takes the elements out of a `Vec[T]`, each `x` is a `T`, and `v` is gone; `for x in &v`
gives borrows of them.
The two operands of a range have the same type, which may be any. A range is a Copy value if they are. A loop goes only
over integers; other ranges are for `contains` and for the keys of an ordered map.

**TYP-52.** `Iterator` is declared in `core.iter`:

```
trait Iterator {
    type ref Item;

    fn next(&mut self) effects [trap, Self] -> Option[Self.Item] in *self;
    // and many methods with bodies, such as `map` and `sum`
}
```

What `next` does is up to the implementation (EFF-21). A `Range` of integers is an iterator too.

An element can borrow what the iterator borrows, and never the iterator itself, so a caller can hold
several elements at once (MEM-18). An implementation whose `Item` is escapable leaves the clause out
(MEM-20). After `next` has returned `Option.none`, what further calls return is up to the
implementation.
