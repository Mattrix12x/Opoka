# 05. Memory: ownership, borrowing, dependence, allocation and layout

*Draft 0.1. Normative, except §12, whose examples are normative test cases and whose prose is
informative.*

Opoka manages memory without a garbage collector and without requiring the programmer to free
anything. Every value has one owner, and values are destroyed when their owner ends. A borrow is a
temporary, second-class reference that the compiler checks: it can never outlive what it
borrows or overlap a conflicting access. There are no lifetime parameters. A function that returns
a borrow names the parameters the borrow may come from (SYN-11), and that name is the only
"lifetime" information a reader or a model ever writes (TD-010, docs/RESEARCH.md §3.3).

The checks are local: each function is checked using only its own body and the signatures of the
functions it calls (P6). Chapter 11 states what unsafe code must preserve for these guarantees to
hold.

## 1. Places, values and ownership

**MEM-1.** A **place** is storage that holds a value:

- a local variable or parameter;
- a field of a place;
- an element of an array place, or of a view (`a[i]`, `v[i]`);
- the referent of a borrow (`*r`);
- the referent of a `Box` (`*b`).

A **temporary** is a value produced by an expression and not yet stored in a place. A temporary
lives until the end of the statement that created it, and a borrow of a temporary must not be used
after that statement. *Checked by the compiler.* To keep a value longer, bind it first:
`let v: Vec[u8] = make(); let s: Span[u8] = v.span();`.

**MEM-2.** Every value has exactly one owner. The owner is a variable, a temporary, a field or element
of an owned value, or a heap allocation owned by a value such as a `Box` or a `Vec`.

**MEM-3.** Using a value of a non-Copy type from a place **moves** it. The value's ownership passes to
the destination, and the place becomes uninitialised. Using a value includes passing it as an
argument, returning it, assigning it, capturing it by move and binding it with `let`.

- A value cannot be moved out through a borrow, out of a view or an array element, or out of a static.
  The library's `replace`, `swap` and `take` exchange values instead.
- A value cannot be moved out of a `Box` through `*b`. `b.into_inner()` gives the value and frees the
  memory.
- A field may be moved out of a local variable whose type has no `Drop` implementation. The
  variable then cannot be used as a whole until that field is assigned again, though its other
  fields can.

*Checked by the compiler.*

**MEM-4.** Using a value of a Copy type copies it and leaves the place initialised (TYP-27).

**MEM-5.** A place must be initialised whenever it is read, borrowed or moved from, on every path
that reaches the use. A `var` without an initialiser and a moved-from place are uninitialised. A
place that is initialised on some paths and not others counts as uninitialised. *Checked by the
compiler, by flow analysis of the function body.*

**MEM-6.** Assigning to an initialised place first evaluates the new value, then destroys the old
value, then stores the new one. Assigning to an uninitialised place stores without destroying
anything.

## 2. Destruction

**MEM-7.** When an initialised owner ends, its value is **destroyed**:

1. If its type implements `Drop`, `drop(&mut self)` runs first.
2. Then its fields are destroyed in declaration order, and array elements in index order.

Local variables end at the end of their block, in reverse order of declaration. Temporaries end at
the end of their statement, in reverse order of creation. A value that has been moved is not
destroyed by its former owner. Only the compiler calls a destructor: `x.drop()` and `Drop.drop(&mut x)` are errors, also in
`unsafe` blocks, because the value would be destroyed again when its owner ends. *Checked by the compiler.*

**MEM-8.** When whether a place is initialised at the end of its scope depends on the path taken, as
after a move in one branch of an `if`, the implementation keeps a flag at run time and destroys the
value only if it is still initialised. This flag is the only run-time cost of ownership. It is
needed only for conditionally moved places.

**MEM-9.** A `defer` block (SYN-23) is scheduled like a local declared at the `defer` statement. At the
end of the enclosing block, deferred blocks and local destructions run together, in reverse order of
their statements. Nothing is destroyed, and no deferred block runs, when the program traps
(chapter 07).

## 3. Borrows

**MEM-10.** `&p` borrows place `p` shared, and `&mut p` borrows it exclusively. Each creates a
**loan** of `p`. The place must be initialised (MEM-5). `&mut p` also requires `p` to be mutable:
`p` must be a `var`, or a field or element of a mutable place, or be reached through `&mut`,
`SpanMut` or an owned `Box` in a mutable place. A `SpanMut` itself need not be a `var` for the library's methods that
change what it shows, such as `v.sort()`. *Checked by the compiler.*

**MEM-11.** A loan is **live** from the point where it is created to the last point where any value
that depends on it may still be used (§4). Liveness follows the function's control flow, not its
blocks. A loan whose dependants are no longer used is not live, even inside the same block. A value
that has been moved away or destroyed is not used any more. A place must not end while a loan of it is
live. *Checked by the compiler.*

Destroying a value uses what it borrows only if a `drop` can look at it: if a type in it implements
`Drop` and is declared `ref`, or if its implementation of `Drop` has a bound on the parameter that
stands for the borrow. A `Vec[str]` may end after the text that it shows.

What an assignment stores is complete before the place is written, so a borrow that only the right side
reads has ended by then: with `a: &u32` a borrow of `p.x`, `p.x = *a;` is accepted if `a` is not used
again.

**MEM-12.** While a shared loan of `p` is live, `p` and every place that overlaps it may be read and
borrowed shared. They may not be assigned, moved from or borrowed exclusively. The one exception is
storage inside a type built on `core.cell.Interior[T]`, which may change while shared. `Atomic`,
`Mutex` and `Cell` are built on it, and their methods decide how a change is synchronised. While a
`match` tries its patterns, what it matches is borrowed shared, so a guard must not change it.
*Checked by the compiler.*

**MEM-13.** While an exclusive loan of `p` is live, `p` and every place that overlaps it may be
used only through that loan. *Checked by the compiler.*

**MEM-14.** Two places **overlap** when one is a prefix of the other. `x` and `x.f` overlap. `x.f` and
`x.g` do not, so two different fields can be borrowed exclusively at the same time. An element
selected by a run-time index, `a[i]`, overlaps the whole of `a`. Disjoint exclusive access to
elements goes through library methods such as `split_at_mut`, which return disjoint views. A `for`
loop over a `SpanMut` visits each element once, so the borrows it gives do not overlap each other.

**MEM-15.** **Reborrowing.** Through `r: &mut T`, the expressions `&mut *r` and `&*r` create new loans
of `*r` that depend on `r`. While such a reborrow is live, `r` cannot be used. Passing `r` where a
parameter of type `&mut T` is expected reborrows it for the duration of the call instead of moving
it, so `r` is usable again after the call. A `SpanMut` is lent to a parameter in the same way, and
`v[a..b]` reborrows a part of it. Both are also lent to a method that takes `self` by value, as in
`v.split_at_mut(2)` or `r.len()`; the result depends on them as its clause says (MEM-20). A closure that captures `&mut r` reborrows it for as long as the
closure lives (SYN-37). A variable or a field whose type is written as `&mut T` or `SpanMut[T]` gets a reborrow too:
after `let s: &mut T = r;`, `s = r;` or `Holder(s: r)`, `r` can be used again when `s` is no longer needed. Without
a written type, `let s = r;` moves `r`, and so does everything that takes a value of any type, as `Option.some(r)`.
Nothing can be lent exclusively from behind a shared borrow (MEM-10).

**MEM-16.** **Receivers borrow last.** For a method call, the exclusive borrow of the receiver takes
effect only when the call starts, after the arguments are evaluated. `v.push(v.len())` is
therefore accepted: `v.len()` reads `v` before `push` borrows it. The same holds for a closure that is
called and changes what it has captured, and for an exclusive borrow `r` that is passed on (MEM-15): in
`fill(r, r.len())`, `r` is lent after `r.len()` has been read. An argument `&mut x` borrows where it
stands.

The operands of one operation are read from left to right, so `(v[0], v)` copies an element and then
moves `v`.

## 4. Dependence

**MEM-17.** Every value of a ref type (TYP-28) has a **dependence**: the set of loans it may use. The
dependence has a part for each **spot** of the type, which is a place where a borrow can be:

- Each `&T`, `&mut T`, view, `str` and `&fn(..)` in the type is a spot, and the spots of what it leads to
  follow.
- A type declared `ref` is one spot, for all that its own fields borrow.
- A generic type has the spots of the arguments for its `ref` parameters.
- In a generic declaration, a type parameter or an associated type that is declared `ref` is one spot.
- Behind a borrow, a trait object is one spot, for all that it hides.

So `&Vec[str]` has two spots, the borrow of the list and the texts. `(str, &u8)` has two, and
`ref struct Pair { a: &u8, b: &u8 }` has one. The compiler computes the parts as follows:

- The first part of `&p` and `&mut p` is the loan that they create, with the loans of the borrows through
  which `p` is reached. The other parts are those of the value in `p`.
- What is read out of a value has the parts of its own spots. A text that is copied out of a list depends
  on what the texts in the list depend on, and not on the list.
- A value that is made of others has at each spot what they have there. The spot of a `ref` type has what
  its fields borrow, apart from fields whose type is a parameter.
- A `static` value (TYP-29) depends on nothing.

A value of an escapable type depends on nothing.

**MEM-18.** The result of a call depends on what the callee's dependence clause names:

- `in p` names the argument given for `p`, and the result depends on what that argument depends on.
  When the argument is a borrow created for the call, as with `v.get(i)` borrowing `v`, the result
  depends on that loan. So `v.get(i)` keeps `v` shared-borrowed for as long as the result is used,
  which prevents `v.push(..)` meanwhile (§12, example 2).
- `in *p` names what the argument refers to. `p` has type `&T` or `&mut T`, and the result depends
  on what the `T` value depends on, but not on the loan of that value. A parser that hands out
  pieces of its input is therefore borrowed only during each call, and the pieces depend on the
  input (§12, example 19).

For `in self` and `in *self`, the argument is the receiver. For `in [a, *b]`, the result depends on
everything that is named. If `p` is a view, `in *p` names what its elements depend on.

What is named reaches the spots of the result as follows:

- A spot that the signature writes out depends on everything that is named. In
  `fn get(&self, i: usize) -> &T in self`, that is the `&`.
- A type parameter `T` depends, spot by spot, on what the `T`s in the named parameters depend on. The
  function knows nothing about `T`, so it can only pass on values that it was given. After
  `let w: str = words[0];`, `w` depends on what the texts in `words` depend on, and `words` can change.
- If a bound, or a function among the parameters, can make a `T` of something else, `T` depends on all of
  that. `F: Fn(A) -> T` makes a `T` of an `A`, and `T: FromText` makes one of a `str`.
- An associated type such as `I.Item` depends on what `I` does, as the implementation for `I` defines it.

**MEM-19.** Inside a function, a returned value of a ref type may depend only on what the function's
dependence clause names: for `p`, on that parameter and whatever it depends on, and for `*p`, only on
what the referent of `p` depends on. It must not depend on a local variable, a temporary or a
parameter that is not named. *Checked by the compiler.*

A method that implements a trait's method keeps to the trait's signature as well, with its own type for
`Self`. A result of type `Self` has at each spot only what the named values of type `Self` have at the
same spot.

With `in *self`, a method can return a copy of a view that `self` holds, because the copy depends on
what the field depends on (MEM-17). It cannot return a new borrow of something that `self` owns, which
depends on the loan of `self`. An exclusive view cannot be copied, so one that is held can be returned
`in self`, or moved out first.

Rationale: in 27 `no_std` Rust crates, 29% of the functions whose result borrows return something
that lives behind the reference they are given, mostly parsers and iterators (TD-053). Rust writes
this as `fn next(&mut self) -> &'a T`. Without `in *self`, a caller could hold only one piece at a
time.

MEM-18 and MEM-19 together make the dependence clause a contract that is checked from both sides.
The caller relies on it without seeing the body, and the body is checked against it without seeing
the callers. That is what keeps the analysis local.

**MEM-20.** A function whose result type is a ref type must have a dependence clause, unless the type
is `static T`. A clause on a function whose result is escapable is an error. *Checked by the
compiler.* Rust elides lifetimes when only one input could be borrowed. Opoka never elides: the
clause is always written (P4). Only a closure may leave it out, because whoever passes it on goes by the
clause of the bound: its result then may depend on every parameter whose type can borrow.

**MEM-21.** In a generic function, a result whose type is a `ref` parameter, or contains one, needs a
dependence clause naming the parameters it may come from. For example:
`fn larger[ref T: Ord](a: T, b: T) -> T in [a, b]`. For escapable instantiations the clause has no
effect. When no parameter has a type that can borrow, as in `fn default() -> Self`, there is nothing to
name: the clause is left out, and the body may return only values that depend on nothing.

## 5. Where ref values may live

**MEM-22.** A value of a ref type may be held only:

- by a local variable, a parameter or a temporary;
- in a field of a ref type;
- as a result of a function with a dependence clause;
- as a capture of a closure, which makes the closure a ref value;
- in a value of a generic type whose parameter is declared `ref`, which makes that a ref value too: a
  `Vec[str]`, an `Option[&T]`.

It must not be stored in a static, in a field of an escapable type, behind a trait object in a box
(TYP-41), in an `Atomic`, or in anything sent to another thread except through a scope that outlives
the thread (chapter 08). A type that changes while it is shared, such as `Cell` or `Mutex`, holds no ref
values, because nobody else who shares it would know. *Checked by the compiler.*

**MEM-23.** A `ref struct` or `ref enum` holds views or borrows, and it depends on everything it holds.
Its fields are not told apart, but what comes with a type parameter is (MEM-17).
A method that returns one of the views it holds declares `in *self`, and a method that returns a
borrow of its own storage declares `in self`. `Cursor.new(input)` in
[ownership.op](examples/ownership.op) returns a `Cursor` that depends on `input`, so the cursor
cannot outlive the bytes it reads, and `cursor.take(n)` returns bytes that can outlive the cursor.

## 6. Storing borrows through exclusive borrows

**MEM-24.** A function may store into the referent of a `&mut` parameter only values that depend on what
the referent held before, or on the arguments named in the parameter's dependence clause. For
`fn hold(&mut self in item, item: &u8)`, the body may store `item`, or values derived from it, in
`self`. *Checked by the compiler, in the callee.* After such a call, the caller adds the dependence
of the named arguments to the dependence of the referent, spot by spot as in MEM-18. In the example,
whatever the receiver refers to now depends on the loan behind `item`, so the receiver cannot be used
after that loan ends.

A borrow that was made through the parameter itself cannot be stored behind it, and no clause allows
that: a value would then borrow from itself, and whoever has it knows nothing about it. Inside one
function, a struct may hold a borrow of one of its own fields. It cannot be moved or borrowed as a
whole after that, as the loan says (MEM-13).

What is stored through a borrow reaches every place from which the borrow was made. If a struct holds
`&mut list`, a method that stores something in the list through the struct changes what `list` depends
on, and what the struct does.

Values of one type parameter `T` may change places behind one parameter without a clause, as in
`fn sort[ref T: Ord](v: SpanMut[T])`. To move something from one spot to another of a type that is
written out, as with the two texts of a `&mut (str, str)`, the clause names the parameter itself:
`p: &mut (str, str) in *p`.

What belongs to a `static` value (TYP-29), or is behind one, can be used for as long as the program runs. Only values that
are `static` themselves may be stored there, in the function that has the value and through any method that is called on it.

A type of functions, as in `&fn(..)` or a bound `F: Fn(..)`, has no clauses for its parameters. A call
through one counts as if its result and the referent of every `&mut` argument named all the arguments.

Nothing can be stored where there is no room for it. A closure stores nothing that it is given in what it has captured
(MEM-25), so nothing gets into a value of a type parameter whose bounds only let it be called, except another value of the same
type. The same holds for a trait object if no method of its trait names something in a clause for its receiver, and for what
leads only to types without borrows.

## 7. Closures

**MEM-25.** A closure expression creates its captures when it is evaluated. A capture `x` moves or
copies `x`, a capture `&x` creates a shared loan of `x`, and a capture `&mut x` an exclusive one. If
`x` is itself a borrow, the loan is one of `*x` and depends on `x` (SYN-37, MEM-15). These loans are
live for as long as the closure value may be used. A closure that captures any borrow is a ref type
(TYP-28) and depends on those loans. In version 0.1, a closure's result may
depend on the closure's own parameters, never on its captures. *Checked by the compiler.*

## 8. Allocation

**MEM-26.** Heap memory comes from an **allocator**, a value whose type implements the unsafe trait
`core.alloc.Allocator`:

```
unsafe trait Allocator safety "allocate returns memory that stays valid for the layout until it is deallocated" {
    fn allocate(&self, layout: Layout) fails AllocError effects [alloc] -> PtrMut[u8];
    unsafe fn deallocate(&self, ptr: PtrMut[u8], layout: Layout) safety "ptr came from allocate on this allocator, with this layout";
    // Has a body that takes new memory and copies.
    unsafe fn reallocate(&self, ptr: PtrMut[u8], layout: Layout, size: usize) fails AllocError effects [alloc] -> PtrMut[u8]
        safety "ptr came from allocate on this allocator, with this layout, and is not used after this has given another";
}
```

`Global` is the default allocator. In a hosted program it is the system heap. A freestanding
program names its own with `@global_allocator` (chapter 10), or has none, in which case no code
that uses `Global` can be linked into it.

**MEM-27.** Owning containers take their allocator as a type parameter with a default:
`Box[T, ref A: Allocator = Global]`, `Vec[T, ref A: Allocator = Global]`. `Vec.new()` uses `Global`,
and `Vec.new_in(&arena)` uses an arena. When the allocator argument is a borrow, the container is a
ref type that depends on that borrow (TYP-30). It therefore cannot outlive the arena, be stored in
an escapable structure or be sent to another thread. All of that follows from the ordinary rules,
with no special case for arenas (§12, example 9).

**MEM-28.** By default, an operation that cannot obtain memory traps. Such operations have both the
`alloc` and the `trap` effect, like `Vec.push`. Every allocating operation also has a variant
whose name starts with `try_`, such as `try_push` and `Box.try_new`. Those variants fail with
`AllocError` instead of trapping. Code that must not trap uses them. Whether there is memory is up to
the machine and not to the program: an implementation may leave out an allocation from `Global` whose
memory nothing uses, and then the operation succeeds.

**MEM-29.** Whether a function can allocate is part of its type: any function that may allocate,
directly or through a call, has the `alloc` effect (chapter 06). Code that must not allocate, such
as an interrupt handler, a real-time loop or an allocator's own implementation, declares effects
without `alloc`, and the compiler checks that nothing it calls allocates. This is Opoka's
compile-time allocation analysis. It is exact for calls the compiler can see. A call through
`dyn` or a function pointer carries its effects in its type.

## 9. Statics

**MEM-30.** An immutable `static` is initialised by compile-time evaluation (chapter 10). It exists for
the whole run of the program and is never destroyed. Its type must be `Sync` (chapter 08), and
`&NAME` has type `static &T`.

**MEM-31.** A `static var` may be read, assigned or borrowed only inside an unsafe block (chapter 11).
Any access can race with another thread or with an interrupt handler, and the compiler cannot
check that one does not. Shared mutable state that is safe to use is a `static` of a `Sync` type,
such as an `Atomic` or a `Mutex`. *Checked by the compiler.*

## 10. Layout

**MEM-32.** Without a layout attribute, the order of fields in memory, the padding and the
representation of enum tags are unspecified. The compiler may reorder fields to reduce padding.
`size_of[T]()` and `align_of[T]()` are compile-time constants. The layout of a type is the same in
every build mode, and the same for every compilation of the type by one compiler version for one
target (P14).

**MEM-33.** `@layout(c)` gives a struct or union the layout of the target C ABI: declaration order,
with C's padding and alignment. On an enum without payloads it gives the tag the representation of
C's `int`. On an enum with payloads it gives a C struct of the tag followed by a C union of the
payloads.

**MEM-34.** `@layout(tag(uN))` makes an enum's tag an unsigned integer of type `uN`. Each variant's tag
value is its position in declaration order, starting at 0, unless the variant has
`@discriminant(n)`. Tag values must be distinct and must fit `uN`. An enum without a layout has no
numbers for its variants, so `@discriminant` is an error there. *Checked by the compiler.*

**MEM-35.** `@layout(packed)` gives a struct or union the layout of `@layout(c)`, but without padding
and with an alignment of 1; `@align(N)` beside it gives the alignment N. A field of a
packed struct may be read and assigned. It may not be borrowed if its type needs an alignment
greater than 1, because the borrow could be misaligned; a pattern that matches what is behind a borrow
borrows it too. Where only the value counts, which is so for operands of comparisons, interpolations,
what `match` takes apart and `&self` of a method, a copy is made of a field whose type is `Copy`.
*Checked by the compiler.*

**MEM-36.** `@layout(bits(uN))` gives a struct a **bit layout** inside one `uN` integer:

- The first field occupies the least significant bits, and the others follow in declaration order.
- Each field is `bool` (1 bit), an integer type `uM` or `iM` (M bits), or an enum without payloads
  that has `@layout(tag(uM))` (M bits).
- Fields named `_` reserve bits. The widths must add up to exactly N.
- Fields are read and assigned by value and cannot be borrowed, as in MEM-35.
- The struct has the size and alignment of `uN`.

`PageEntry` in [hardware.op](examples/hardware.op) is an example. *Checked by the compiler.*

**MEM-37.** `@align(N)` raises the alignment of a type, a static or the code of a function to N. N must be
a power of two and no less than the natural alignment. *Checked by the compiler.*

## 11. What the rules guarantee

**MEM-38.** In a program with no unsafe code, the rules of this chapter, with those of chapter 08,
guarantee all of the following:

- every read sees an initialised value of the place's type;
- no access goes through a dangling, null or misaligned borrow;
- no value is destroyed twice or used after it is destroyed;
- no two accesses to the same place race;
- an index out of bounds traps instead of reaching memory.

Leaks remain possible: through reference-counting cycles, through `Box.leak`, and through
`core.mem.forget` for values that are not linear. Leaking is safe. Unsafe code must preserve every
guarantee listed here (chapter 11).

## 12. Worked counterexamples

*The examples are normative test cases. Each block starting `// rejects: RULE` must be rejected for
breaking that rule, and each starting `// accepts` must be accepted. `opspec.py check` verifies that
every block parses and that every cited rule exists. The Phase 4 compiler's tests check the
verdicts.*

**Example 1: use after move.** `consume(v)` moves `v`, so the second call reads an uninitialised
place.

```opoka
// rejects: MEM-5
fn consume(v: Vec[u8]) {
}

fn twice() effects [alloc, trap] {
    var v: Vec[u8] = Vec.new();
    v.push(1);
    consume(v);
    consume(v);
}
```

**Example 2: invalidating a view while iterating.** `v.span()` depends on a shared reborrow of `*v`
(MEM-18), and the loop keeps that view live. `push` needs `*v` exclusively, and could reallocate
the storage the view points into.

```opoka
// rejects: MEM-12
fn duplicate(v: &mut Vec[u32]) effects [alloc, trap] {
    for x in v.span() {
        v.push(*x);
    }
}
```

**Example 3: the same task, accepted.** Each element is copied out before `push` runs, so no view is
live across the call.

```opoka
// accepts
fn duplicate(v: &mut Vec[u32]) effects [alloc, trap] {
    let n: usize = v.len();
    for i in 0..n {
        let x: u32 = v[i];
        v.push(x);
    }
}
```

**Example 4: the receiver borrows last (MEM-16).** `v.len()` is evaluated before `push` borrows `v`.

```opoka
// accepts
fn append_length(v: &mut Vec[usize]) effects [alloc, trap] {
    v.push(v.len());
}
```

**Example 5: returning a borrow of a local.** The result would depend on `local`, which ends when the
function returns.

```opoka
// rejects: MEM-19
fn pick(a: &u32) -> &u32 in a {
    let local: u32 = *a + 1;
    return &local;
}
```

**Example 6: returning a borrow the clause does not name.** Callers rely on `in a` and may end the
loan behind `b` while the result is still in use.

```opoka
// rejects: MEM-19
fn first_of(a: &u32, b: &u32) -> &u32 in a {
    return b;
}
```

**Example 7: no dependence clause.** The clause is never inferred (MEM-20).

```opoka
// rejects: MEM-20
fn first(items: Span[u32]) -> &u32 {
    return &items[0];
}
```

**Example 8: a borrow in an ordinary struct, and in containers.** An escapable struct cannot hold a
borrow (TYP-28). A `Cell` cannot either, because its parameter is not declared `ref` (TYP-30). A `Vec`
can, and is then a ref value itself (MEM-22).

```opoka
// rejects: TYP-28
struct Holder {
    value: &u32,
}
```

```opoka
// rejects: TYP-30
use core.cell.Cell;

fn keep(a: &u32) {
    let c: Cell[&u32] = Cell.new(a);
}
```

```opoka
// accepts
fn long_words(text: str) effects [alloc, trap] -> Vec[str] in text {
    var words: Vec[str] = Vec.new();
    for word in text.split(' ') {
        if word.len() > 3 {
            words.push(word);
        }
    }
    return words;
}
```

**Example 9: a box that would outlive its arena.** `Box[u64, &Arena]` depends on the arena borrow
(MEM-27). The result depends on `local`, which ends at the return.

```opoka
// rejects: MEM-19
use alloc.arena.Arena;

fn make(outer: &Arena) effects [alloc, trap] -> Box[u64, &Arena] in outer {
    let local: Arena = Arena.new();
    return Box.new_in(7, &local);
}
```

**Example 10: two exclusive borrows of one place.** `a` is still used after `b` is created.

```opoka
// rejects: MEM-13
fn alias() {
    var x: u32 = 0;
    let a: &mut u32 = &mut x;
    let b: &mut u32 = &mut x;
    *a = 1;
    *b = 2;
}
```

**Example 11: disjoint fields, accepted (MEM-14).**

```opoka
// accepts
struct Pair {
    left: u32,
    right: u32,
}

fn bump_both(p: &mut Pair) {
    let l: &mut u32 = &mut p.left;
    let r: &mut u32 = &mut p.right;
    *l += 1;
    *r += 1;
}
```

**Example 12: a closure's capture is a live loan.** The closure holds an exclusive loan of `n` from its
creation to its last call (MEM-25), and the assignment to `n` falls in between.

```opoka
// rejects: MEM-13
fn count() {
    var n: u32 = 0;
    var bump = fn [&mut n] () {
        *n += 1;
    };
    n = 5;
    bump();
}
```

**Example 13: a borrow of a temporary kept past its statement (MEM-1).** The `Vec` that `make()` returns
is destroyed at the end of the `let` statement, and `s` still views it.

```opoka
// rejects: MEM-1
fn make() effects [alloc, trap] -> Vec[u8] {
    return Vec.new();
}

fn first_len() effects [alloc, trap] -> usize {
    let s: Span[u8] = make().span();
    return s.len();
}
```

**Example 14: storing a borrow through `&mut` without a clause (MEM-24).** And the accepted version,
whose clause tells callers that `slot` now depends on `v`.

```opoka
// rejects: MEM-24
ref struct Slot {
    value: &u32,
}

fn fill(slot: &mut Slot, v: &u32) {
    slot.value = v;
}
```

```opoka
// accepts
ref struct Slot {
    value: &u32,
}

fn fill(slot: &mut Slot in v, v: &u32) {
    slot.value = v;
}
```

**Example 15: a linear value dropped (TYP-31).**

```opoka
// rejects: TYP-31
linear struct Frame {
    addr: usize,
}

fn lose(addr: usize) {
    let frame: Frame = Frame(addr: addr);
}
```

**Example 16: a linear value lost on a failure path (TYP-32).** If `map` fails, `try` returns from the
function with `frame` unconsumed. The accepted version releases it in the handler.

```opoka
// rejects: TYP-32
linear struct Frame {
    addr: usize,
}

enum MapError {
    full,
}

fn map(frame: &Frame) fails MapError {
    fail MapError.full;
}

fn release(frame: Frame) {
    let Frame(addr) = frame;
}

fn map_then_release(frame: Frame) fails MapError {
    try map(&frame);
    release(frame);
}
```

```opoka
// accepts
linear struct Frame {
    addr: usize,
}

enum MapError {
    full,
}

fn map(frame: &Frame) fails MapError {
    fail MapError.full;
}

fn release(frame: Frame) {
    let Frame(addr) = frame;
}

fn map_then_release(frame: Frame) fails MapError {
    map(&frame) catch e {
        release(frame);
        fail e;
    };
    release(frame);
}
```

**Example 17: a mutable static outside unsafe code (MEM-31).**

```opoka
// rejects: MEM-31
static var COUNTER: u64 = 0;

fn bump() {
    COUNTER += 1;
}
```

**Example 18: borrowing a misaligned packed field (MEM-35).**

```opoka
// rejects: MEM-35
@layout(packed)
struct Header {
    kind: u8,
    length: u32,
}

fn length_of(h: &Header) -> &u32 in h {
    return &h.length;
}
```

**Example 19: several pieces of one input, accepted (MEM-18).** Each call borrows `cursor` exclusively,
but only while it runs. `a` and `b` depend on `input`. With `in self`, `a` would depend on the first
exclusive loan, and the second call would be rejected (MEM-13).

```opoka
// accepts
ref struct Cursor {
    rest: Span[u8],
}

impl Cursor {
    fn take(&mut self, n: usize) -> Span[u8] in *self {
        let first: Span[u8] = self.rest[0..n];
        self.rest = self.rest[n..self.rest.len()];
        return first;
    }
}

fn starts_alike(input: Span[u8], n: usize) -> bool {
    var cursor: Cursor = Cursor(rest: input);
    let a: Span[u8] = cursor.take(n);
    let b: Span[u8] = cursor.take(n);
    return a[0] == b[0];
}
```

**Example 20: owned storage behind `*`.** `Buffer` owns its bytes and depends on nothing. The view is a
new borrow of `self.bytes`, so it depends on the loan of `self`, and the clause has to be `in self`.

```opoka
// rejects: MEM-19
struct Buffer {
    bytes: [u8; 64],
    used: usize,
}

impl Buffer {
    fn filled(&self) -> Span[u8] in *self {
        return self.bytes.span()[0..self.used];
    }
}
```

**Example 21: closures that borrow, accepted.** `F` takes them without the word `ref` (TYP-30). `total` is
itself a borrow, so the closure borrows what it leads to, and inside `*total` is the number (SYN-37).

```opoka
// accepts
fn each[F: FnMut(u32)](values: Span[u32], f: &mut F) {
    for v in values {
        f(*v);
    }
}

fn add_all(values: Span[u32], total: &mut u32) {
    each(values, &mut fn [&mut total] (v: u32) {
        *total += v;
    });
    *total += 1;
}
```

**Example 22: a closure that is kept.** The box may outlive everything that the closure borrows, so `f`
must be `static F` (TYP-30).

```opoka
// rejects: TYP-30
trait Action {
    fn act(&self);
}

struct Call[F] {
    f: F,
}

impl[F: Fn()] Action for Call[F] {
    fn act(&self) {
        self.f();
    }
}

fn later[F: Fn()](all: &mut Vec[Box[dyn Action]], f: F) effects [alloc, trap] {
    all.push(Box.new(Call(f: f)));
}
```

**Example 23: a list ends, and what it showed goes on, accepted.** `words` is a list of this function, and
the texts in it depend on `text` (MEM-17, MEM-18).

```opoka
// accepts
fn longest(text: str) effects [alloc, trap] -> str in text {
    var words: Vec[str] = Vec.new();
    for word in text.split(' ') {
        words.push(word);
    }
    var best: str = "";
    for word in words.span() {
        if word.len() > best.len() {
            best = *word;
        }
    }
    words.clear();
    return best;
}
```

**Example 24: a list that outlives what it shows.** `push` stores the borrow in `names`, which is used
after `name` has ended (MEM-24, MEM-11).

```opoka
// rejects: MEM-11
fn first_name() effects [alloc, trap] -> usize {
    var names: Vec[str] = Vec.new();
    {
        let name: String = String.from("Ada");
        names.push(name.as_str());
    }
    return names[0].len();
}
```

**Example 25: storing through a struct.** `log` holds `lines` exclusively. What `note` stores through
`log` is in `lines` afterwards (MEM-24).

```opoka
// rejects: MEM-11
ref struct Log {
    lines: &mut Vec[str],
}

fn note(log: &mut Log in line, line: str) effects [alloc, trap] {
    log.lines.push(line);
}

fn run() effects [alloc, trap] -> usize {
    var lines: Vec[str] = Vec.new();
    {
        let text: String = String.from("started");
        var log: Log = Log(lines: &mut lines);
        note(&mut log, text.as_str());
    }
    return lines[0].len();
}
```

**Example 26: a trait object in a box that would hide a borrow (TYP-41).** `&dyn Shout` can be used
instead, because it is a borrow itself.

```opoka
// rejects: TYP-41
trait Shout {
    fn shout(&self) -> usize;
}

ref struct Word {
    text: str,
}

impl Shout for Word {
    fn shout(&self) -> usize {
        return self.text.len();
    }
}

fn keep(text: str) effects [alloc, trap] -> Box[dyn Shout] {
    return Box.new(Word(text: text));
}
```
