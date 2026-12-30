# 06. Effects

*Draft 0.1. Normative, except where marked informative. The examples in §8 are normative test
cases.*

An effect is something a function may do besides computing its result: allocate, trap, block,
suspend or perform I/O. Every function's effects are part of its signature and are checked. A
reader, a model or a compiler can therefore tell from a signature alone whether a call might
allocate, wait or stop the program. That is what makes properties such as "this interrupt handler
never blocks" checkable instead of conventions (P8, TD-011).

## 1. The effects

**EFF-1.** Version 0.1 has five effects:

| Effect | A function with it may |
|---|---|
| `alloc` | obtain memory from an allocator (EFF-13) |
| `block` | wait for another thread, a device or time (EFF-15) |
| `io` | communicate with anything outside the program's memory (EFF-17) |
| `suspend` | suspend the running task until something it awaits completes (EFF-16) |
| `trap` | stop the program with a trap (EFF-14) |

**EFF-2.** These are not effects, and declaring a function's effects says nothing about them:

- running forever;
- releasing memory or destroying values (EFF-12);
- reading and writing the program's own memory, which ownership governs (chapter 05);
- using stack space. Exhausting the stack traps, whatever a function's effects;
- taking time.

## 2. Declaring effects

**EFF-3.** A function's **declared effects** are the effects listed in its `effects [..]` clause.
Without a clause, they are `[trap]`. `effects []` declares that the function has none. The same
holds for function types, for closures with a clause and for `Fn` bounds (TYP-40). A list holds
effect names, effect parameters (EFF-8) and type parameters (EFF-21), each at most once. *Checked by the compiler.*

Rationale: almost every function does arithmetic or indexing, and both can trap (TYP-6), so
`[trap]` is the default. A function that must never trap says so with `effects []`, and the
compiler holds it to that. TD-011 had made "no clause" mean no effects at all. With that rule,
every ordinary function would need `effects [trap]`, and leaving it out would be the most common
error a model makes (P3).

**EFF-4.** In canonical form, effect names come first, in the order `alloc`, `block`, `io`,
`suspend`, `trap`, followed by `Self` and the parameters in the order they are declared. A clause that
equals the default, `effects [trap]`, is omitted, except on a closure, where no clause means the
effects of its body (EFF-9).

## 3. Checking

**EFF-5.** Each operation in a body has these effects:

| Operation | Effects |
|---|---|
| integer `+`, `-`, `*`, and unary `-` on a signed integer (TYP-6) | `trap` |
| integer `/` and `%`, unless the divisor is a literal other than 0 and -1 | `trap` |
| shifts, unless the amount is a literal less than the bit width | `trap` |
| indexing an array or a view (TYP-14, TYP-18), unless it is an array and the index a literal | `trap` |
| `trap(..)` | `trap` |
| a hole `todo(..)` | none: holes are exempt from effect checking (HOL-4) |
| a contract checked at run time (chapter 12) | `trap` |
| a call, including an operator or index that calls a trait method (TYP-38) | the callee's declared effects (EFF-7) |
| `await e` | `suspend` |
| a volatile read or write | `io` |
| `asm(..)` without `pure` or `noio` among its options | `io` |

So `x / 10`, `x << 4` and `table[3]` cannot trap, and a reader sees why at the same place. An operation on
literals alone has no effects, because the compiler calculates it (TYP-6), and its result counts as a
literal.

A constant counts as a literal here if its value is written with integer literals, other such constants, and `+`, `-`, `*`, `/`,
`%` and `<<`, so `x % PAGE` cannot trap either. If an operation on such constants would trap, it has the effect `trap`
and is no error: whether it is ever reached can depend on the same constants.

Every other operation has no effects. That includes float arithmetic, comparisons of primitives,
bitwise operations, conversions, moves, copies, borrows, atomic operations and destruction
(EFF-12).

**EFF-6.** The effects of a function's body must be within its declared effects. A diagnostic names
the operation, the effect it needs and the clause that would allow it (P12). *Checked by the
compiler.*

**EFF-7.** A call contributes its callee's declared effects, with effect parameters replaced by their
arguments. The callee's body is never looked at. Effects are therefore checked one function at a
time, like ownership (P6).

## 4. Effect polymorphism

**EFF-8.** A generic parameter `effect E` stands for a set of effects. It may appear in effect lists:
`effects [E]`, or `effects [alloc, trap, E]`. Its argument is inferred from the types of a call's
arguments, usually from a closure or function value passed in, so every effect parameter must
occur in the type of at least one parameter. There is no syntax for writing effect arguments
explicitly: where a type or a trait has an effect parameter, as `Args[effect E]` in `core.fmt`, what is written for
it is the name of an effect parameter, `Args[E]`. An effect that stands beside `E` in a list is not part of `E`: for a closure with
`[io, suspend]`, the bound `effects [suspend, E]` makes `E` the set `[io]`. `E` never contains
`suspend`: a function that does not wait for what it calls cannot call something that suspends, so
one that does says so in its bound (CON-10). *Checked by the compiler.*

Rationale: effect systems are workable when higher-order code is generic over effects, as in
Koka, and unworkable without that, as Java's checked exceptions showed (TD-011). In
[effects.op](examples/effects.op), `apply_all` has exactly the effects of the closure it is given.

**EFF-9.** A closure with no `effects` clause has the effects of its body. A closure with a clause has
the declared effects, and its body is checked against them (EFF-6). The closure's `Fn` traits carry
its effects (TYP-40).

**EFF-10.** A function value or borrowed closure whose effects are a subset of the expected effects
may be used where those effects are expected (TYP-3). A closure satisfies a bound
`Fn(..) effects [X]` when its effects are within `X`. When `X` contains an effect parameter,
inference binds the parameter to exactly the closure's effects.

**EFF-21.** In an effect list, the name of a type parameter stands for what the values of that type do when they are
used:

- for a function or a closure, the effects of calling it. `F: FnMut(T) effects [trap, F]` accepts a closure with any
  effects but `suspend` (EFF-8), and a function that calls it has `F` among its effects too;
- for any other type, the effects of its methods that implement a trait's method declared with `Self` in its list.

`Self` stands for the implementing type in a trait. A method that a trait declares with `effects [trap, Self]` may
have any effects but `suspend` in an implementation, and whoever calls it through a bound `I: Iterator` has the
effect `I`. Where the type is known, its effects are known too. So a loop over `v.iter()` has the effect `trap`, and
one over `v.iter().map(f)` has the effects of `f` as well. A trait with such a method cannot be used as `dyn`
(TYP-41). *Checked by the compiler.*

Rationale: an iterator that reads a file has the effect `io`, one that makes strings `alloc`, and most have none of
them. Without this rule, either no iterator could do such things, or all functions with loops would have to say that
they do.

## 5. Traits, dynamic calls and destruction

**EFF-11.** A trait method's declared effects bound every implementation of it, so an implementation
may declare the same effects or fewer, unless the trait says `Self` (EFF-21). A call resolved to a concrete implementation has that
implementation's declared effects. A call through `dyn` or through a generic bound has the trait
method's declared effects. *Checked by the compiler.*

**EFF-12.** `Drop.drop` is declared `fn drop(&mut self) effects []`, so by EFF-11 no destructor has
effects. Releasing memory is not the `alloc` effect. Implicit destruction therefore never adds
effects to a function.

Rationale: generic code destroys values of types it does not know at almost every return.
Tracking destructor effects would put `alloc` and `io` on nearly every generic function, and
the effects would stop telling anyone anything. Giving a file back to the system is like giving back
memory. Where the release can fail and that matters, there is a method besides, such as `close` of a
file, whose signature shows the failure, or the type is linear (TYP-31). The cost is stated in
KNOWN_LIMITATIONS.md: version 0.1 does not stop an interrupt handler from freeing heap memory.

## 6. The individual effects

**EFF-13.** `alloc` is the effect of calling `Allocator.allocate` (MEM-26), directly or through a
function that declares `alloc`. It does not include `trap`. An operation that traps when memory
runs out declares both (MEM-28).

**EFF-14.** `trap` is the effect of the operations marked `trap` in EFF-5 and of calls to functions
that declare it. A function without `trap` can return normally, fail through its `fails` channel,
call a function returning `never` that has no `trap`, or run forever. It cannot stop the program by
itself, except by exhausting the stack (EFF-2).

**EFF-15.** `block` is the effect of waiting for another thread, a device or time. That covers
locking a mutex, waiting on a condition, sending to a full channel, receiving from an empty one,
joining a thread, sleeping, parking and blocking I/O. A blocking I/O call has both `block` and `io`.
Reading and writing files and the standard streams counts as `io` alone, because the wait is for a device and
cannot be for another part of the program.
What a thread waits for is no effect of the function that has started it (CON-6).

**EFF-16.** `suspend` is the effect of `await` and of calling a function that declares `suspend`. Such
a function is a task body. It runs only when another `suspend` function awaits it or when it is
given to an executor (chapter 08). Its body compiles to a state machine that can pause at each
`await`, and what it needs afterwards lies in a frame of known size (CON-25, TD-126).

**EFF-17.** `io` is the effect of communicating with anything outside the program's memory:

- operating-system calls for files, networks, terminals, clocks, randomness, the environment and
  processes;
- volatile memory accesses, which is how memory-mapped devices are reached (chapter 11);
- inline assembly without `pure` (EFF-5);
- calls to foreign functions that declare `io` (EFF-18).

## 7. Boundaries and restricted contexts

**EFF-18.** A foreign function declaration states its effects like any other function, and without a
clause they are `[trap]`. The compiler cannot verify them. A foreign function that does something
its declaration does not state breaks an obligation of the unsafe code that calls it (chapter 11).

**EFF-19.** Some contexts limit effects whatever the function declares:

| Context | Allowed effects |
|---|---|
| a function marked `@interrupt` (chapter 10) | `io` only |
| compile-time evaluation (chapter 10) | `trap` only |
| `Drop.drop` | none (EFF-12) |
| a function or closure given to a spawner or executor | what the spawner's bound allows (chapter 08) |

*Checked by the compiler.*

**EFF-20.** Effects are erased before code generation. They exist only at compile time and cost
nothing at run time.

## 8. Examples

**Example 1: a missing effect.** `push` may allocate (and trap), but `record` declares only the
default, `[trap]`.

```opoka
// rejects: EFF-6
fn record(log: &mut Vec[u32], value: u32) {
    log.push(value);
}
```

**Example 2: a function that promises not to trap.** `i + 1` can overflow and trap.
`wrapping_add` cannot.

```opoka
// rejects: EFF-6
fn next_index(i: usize) effects [] -> usize {
    return i + 1;
}
```

```opoka
// accepts
fn next_index(i: usize) effects [] -> usize {
    return i.wrapping_add(1);
}
```

**Example 3: effect polymorphism.** The closure has no effects, so `E` is bound to the empty set and
`mask_all` keeps its `effects []` promise.

```opoka
// accepts
fn map_in_place[F: Fn(u32) effects [E] -> u32, effect E](values: SpanMut[u32], f: &F) effects [E] {
    for v in values {
        *v = f(*v);
    }
}

fn mask_all(values: SpanMut[u32]) effects [] {
    map_in_place(values, &fn (x: u32) -> u32 {
        return x & 0xff;
    });
}
```

**Example 4: an effect parameter that nothing determines.** `E` does not occur in any parameter's
type, so no call can infer it.

```opoka
// rejects: EFF-8
fn run[effect E](count: u32) effects [E] {
}
```

**Example 5: an implementation with more effects than its trait.** Callers through `dyn Sensor`
rely on the trait's `[io]`.

```opoka
// rejects: EFF-11
trait Sensor {
    fn read(&self) effects [io] -> u32;
}

struct Thermometer {
    port: u16,
}

impl Sensor for Thermometer {
    fn read(&self) effects [alloc, io] -> u32 {
        return u32.from(self.port);
    }
}
```

**Example 6: an interrupt handler that may block.** The declaration is consistent with the body, but
an interrupt handler may only perform `io`.

```opoka
// rejects: EFF-19
use std.sync.Mutex;
use std.sync.MutexGuard;

static TICKS: Mutex[u64] = Mutex.new(0);

@interrupt
fn on_tick() effects [block] {
    var guard: MutexGuard[u64] = TICKS.lock();
    *guard = guard.wrapping_add(1);
}
```

**Example 5: an iterator that allocates.** The closure makes strings, so going over its results allocates.

```opoka
// rejects: EFF-6
fn letters(names: Span[u32]) -> usize {
    var sum: usize = 0;
    for name in names.iter().map(fn (n: &u32) effects [alloc, trap] -> String {
        return String.format(f"{n}");
    }) {
        sum += name.len();
    }
    return sum;
}
```

```opoka
// accepts
fn count_all[ref I: Iterator](values: I) effects [trap, I] -> usize {
    var rest: I = values;
    var n: usize = 0;
    for _ in &mut rest {
        n += 1;
    }
    return n;
}

fn how_many(numbers: Span[u32]) -> usize {
    return count_all(numbers.iter());
}
```
