# 07. Errors: failures, absent values, traps and cleanup

*Draft 0.1. Normative, except where marked informative. The examples in §7 are normative test
cases.*

Opoka separates two kinds of error (TD-012):

- A **failure** is an expected outcome, such as malformed input, a missing file or a full buffer.
  It is a typed value returned through the function's `fails` channel. The caller must handle it,
  and every place where a failure can arise is visible in the text.
- A **trap** is a programming error or an exhausted resource, such as an overflow, an index out
  of bounds or a failed assertion. It cannot be handled: the program stops.

There are no exceptions and no unwinding. A failure moves up one call at a time, and only where
the code says so (P7).

## 1. Failures

**ERR-1.** A function with `fails E` either returns a value of its result type or **fails** with a
value of type `E`. `E` is a named type (SYN-10), and it must be escapable, so an error value never
borrows from the function's arguments. An enum whose variants name the possible failures is the
usual choice. A struct can carry richer data, as in `io.Error`. *Checked by the compiler.*

**ERR-2.** `fail e;` evaluates `e`, which must have the function's error type. It then leaves the
function exactly as `return` would: deferred blocks run and locals are destroyed (§4). The call
then fails with the value of `e`.

**ERR-3.** A call to a function that has a `fails` clause is a **failing call**. Every failing call is
handled at the place it appears, in exactly one of two ways:

- it is inside the operand of a `try` (ERR-4);
- it is the left operand of a `catch` (ERR-6).

A failing call that is handled by neither is an error, and its diagnostic offers both forms.
*Checked by the compiler.*

**ERR-4.** `try e` propagates. Every failing call inside `e` must have exactly the error type of the
enclosing function or closure. If one of them fails, the enclosing function fails with the same
error value, after the cleanup of ERR-2. A `try` whose operand contains no failing call is an
error, because the marker would claim a failure point that does not exist. *Checked by the
compiler.*

**ERR-5.** Error types never convert implicitly: `try` requires the types to be identical. A failure
of another type is converted by `catch`:

```
let raw: u32 = parse_u32(text) catch e => fail ConfigError.parse(e);
```

Rationale: Rust's `?` converts errors through `From` implementations that the call site does not
show. In Opoka every conversion is visible where it happens (P7).

**ERR-6.** `call catch name => rhs` and `call catch name { block }` handle one failing call. The left
operand must be a single call to a failing function, or the `await` of one, with no other failing call
inside it.

- If the call returns, the expression has its value.
- If the call fails, `name` is bound to the error value. Then `rhs` is evaluated, and it must have
  the call's result type or `never`. In the block form the block runs, and it must not complete
  normally: it ends by failing, returning, breaking, continuing or trapping. The block may complete
  normally if the call has no result, because then the expression lacks no value.

`_` may be used as the name. *Checked by the compiler.*

**ERR-7.** `Result.catching(f)` calls a closure `f` of type `fn() fails E -> T` and returns the outcome
as a `Result[T, E]` value. `r.get()` on a `Result[T, E]` is a failing call of type `T` with error
type `E`, so a stored outcome can be propagated again with `try r.get()`. `Result` is for storing
and passing outcomes, as when collecting them from several tasks. A function does not return
`Result` to signal its own failure; it declares `fails` (TYP-22).

## 2. Absent values

**ERR-8.** `e orelse rhs` unwraps `e: Option[T]`. If `e` is `Option.some(v)`, the expression is `v`. If
it is `Option.none`, `rhs` is evaluated, and it must have type `T` or be a control transfer:
`fail expr`, `return`, `return expr`, `break` or `continue` (SYN-32). Instead of `rhs`, a block can
stand there, for what has to happen before leaving. Like that of a handler (ERR-6), it must not complete normally
unless `T` is `()`. `Option` is for absence that is
normal, such as a key not in a map or the end of a sequence. When absence needs an explanation, the
function fails instead.

## 3. Discarded values

**ERR-9.** An expression statement must have type `()` or `never`, or be a call of a function marked
`@discardable` (ATT-15). A value of any other type is discarded only by writing `let _ = e;`. *Checked by the
compiler.*

A discarded value is destroyed at once. If `e` is a variable, or a field that can be moved, the value
moves out of it first, so `let _ = guard;` ends a guard, and gives its lock back, before the end of the
block.

Rationale: an ignored result is how C programs lose errors, and the C code models learned from
ignores many of them. Making the discard explicit costs a few tokens, and the compiler points to
the line.

## 4. Cleanup

**ERR-10.** Whenever a block is left without a trap (by completing normally, or by `return`, `fail`,
`break`, `continue`, or a `try` or `catch` that leaves it), its deferred blocks run and its locals
are destroyed, in reverse order of their statements (MEM-9). Cleanup runs for each block that is
left, innermost first.

## 5. Traps

**ERR-11.** A program traps when:

- integer arithmetic overflows, divides by zero or shifts too far (TYP-6);
- an index or a slice is out of bounds (TYP-14, TYP-18);
- `trap(message)` is called, or `assert(condition)` is called with a false condition;
- a hole is reached (chapter 12), or a contract is checked at run time and does not hold;
- an operation that traps when memory runs out cannot get memory (MEM-28);
- the stack is exhausted (EFF-2).

`trap` has type `fn(message: static str) -> never`. `assert` and the trapping checks are never
removed in any build mode (P10).

**ERR-12.** When a hosted program traps, it writes a trap report to standard error, then ends the
whole process with an implementation-defined status that signals abnormal termination. The report
gives the kind of trap, its message and its source location. The implementation may add a
backtrace, and the values that a failed `assert` has compared. `assert(a and b)` traps at the
operand that is false. No deferred block runs, no destructor runs and nothing unwinds. Other threads end with
the process.

When a freestanding program traps, it calls the function that the program marks `@trap_handler`
(chapter 10). That function has the type `fn(report: &TrapReport) effects [io] -> never`, where
`core.trap.TrapReport` has the message, `what`, and the source location, `place`, as texts. The
function cannot trap itself, because its type does not allow it.

**ERR-13.** Traps are deterministic. A program that traps for a given input traps at the same
operation in every build mode and at every optimisation level. Every `io` effect that precedes the
trap in the program's order has happened, and none that follows it has. Optimisations may move or
merge checks only when they preserve this. *Checked by the Phase 4 compiler's tests; optimisations
are constrained by TD-026.*

Rationale: Swift and Zig also end the program on a trap. With no unwinding there is no
exception-safety discipline to follow and no hidden control flow. The cost is that a hosted server
must contain faults at the process level, by restarting a worker process. A later version may add
opt-in unwinding for hosted targets if a concrete need appears (TD-012).

## 6. The entry point and diagnostics

**ERR-14.** In a hosted executable, `main` may declare `fails E` if `E` implements `Format`. If `main`
fails, the program writes the formatted error to standard error and exits with status 1. If `main`
returns, the program exits with status 0. A trap exits abnormally (ERR-12).

**ERR-15.** An implementation may record an **error-return trace**: the `fail`, `try` and `catch`
sites a failure has passed through. It may show the trace when a failure leaves `main` or is
reported in a test. The trace is diagnostic only, and it must not change any result or effect, in
any build mode.

## 7. Examples

**Example 1: an unhandled failing call.**

```opoka
// rejects: ERR-3
enum ParseError {
    empty,
}

fn parse(text: str) fails ParseError -> u32 {
    if text.is_empty() {
        fail ParseError.empty;
    }
    return 1;
}

fn twice(text: str) fails ParseError -> u32 {
    let n: u32 = parse(text);
    return n * 2;
}
```

**Example 2: `try` with a different error type.** `try` never converts (ERR-5).

```opoka
// rejects: ERR-4
enum ParseError {
    empty,
}

enum ConfigError {
    parse(ParseError),
}

fn parse(text: str) fails ParseError -> u32 {
    fail ParseError.empty;
}

fn load(text: str) fails ConfigError -> u32 {
    return try parse(text);
}
```

**Example 3: the conversion, written with `catch`.**

```opoka
// accepts
enum ParseError {
    empty,
}

enum ConfigError {
    parse(ParseError),
}

fn parse(text: str) fails ParseError -> u32 {
    fail ParseError.empty;
}

fn load(text: str) fails ConfigError -> u32 {
    let n: u32 = parse(text) catch e => fail ConfigError.parse(e);
    return n;
}
```

**Example 4: a handler block that falls through.** The block must leave, because otherwise the
expression would have no value.

```opoka
// rejects: ERR-6
enum ParseError {
    empty,
}

fn parse(text: str) fails ParseError -> u32 {
    fail ParseError.empty;
}

fn lenient(text: str) -> u32 {
    let n: u32 = parse(text) catch e {
        let _ = e;
    };
    return n;
}
```

**Example 5: a failure that does not matter, accepted.** The call has no result, so the block may end.

```opoka
// accepts
enum FullError {
    full,
}

fn note(log: &mut Vec[u32], x: u32) fails FullError effects [alloc, trap] {
    if log.len() == 100 {
        fail FullError.full;
    }
    log.push(x);
}

fn work(log: &mut Vec[u32]) effects [alloc, trap] {
    note(log, 1) catch _ {
    };
}
```

**Example 6: a discarded result.** `pop` returns `Option[u32]`.

```opoka
// rejects: ERR-9
fn look(v: &Vec[u32]) {
    v.first();
}
```

```opoka
// accepts
fn drop_last(v: &mut Vec[u32]) {
    let _ = v.pop();
}
```

**Example 7: a `try` with nothing to propagate.**

```opoka
// rejects: ERR-4
enum E {
    bad,
}

fn double(x: u32) fails E -> u32 {
    return try x * 2;
}
```

**Example 8: `orelse` leaving a loop.**

```opoka
// accepts
fn sum_until_none(values: Span[Option[u32]]) -> u32 {
    var total: u32 = 0;
    for v in values {
        let x: u32 = *v orelse break;
        total += x;
    }
    return total;
}
```
