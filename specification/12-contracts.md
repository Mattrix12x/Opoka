# 12. Contracts and holes

*Draft 0.1. Normative, except where marked informative. The examples in §3 are normative test
cases.*

A contract states what a function requires and what it ensures, in Opoka expressions that the
compiler checks at run time and that a verifier can later prove (TD-030). A hole stands for code
not yet written. A program with holes is still checked, and the compiler says what each hole must
be (TD-032). Both exist for the same reason: a model that writes code benefits from statements it
can check against, and from a precise description of what is missing (P13, P17).

## 1. Contracts

**CTR-1.** A function or trait method may have any number of `requires e` and `ensures e` clauses,
after its result type and `safety` clause (SYN-9). Each `e` is an expression of type `bool`.

**CTR-2.** A contract expression has no effects other than `trap`. It may call only functions whose
effects are at most `[trap]` and which have no `&mut` parameters, so evaluating a contract cannot
change the program's state. *Checked by the compiler.*

**CTR-3.** Names in contracts:

- In `requires`, parameters denote their values on entry.
- In `ensures`, a borrow parameter's referent denotes its state when the function returns. A
  parameter passed by value may be used only inside `old(..)` unless its type is `Copy`, because
  the body may have moved it.
- `result` denotes the returned value. It may appear only in `ensures`, and only when the result
  type is neither `()` nor `never`.
- A function with contracts must not have a parameter named `result` or `old`.

*Checked by the compiler.*

**CTR-4.** `old(e)` in an `ensures` clause is the value `e` had on entry to the function, after the
`requires` clauses were checked. `e` must have a Copy type, and `old` may appear only in `ensures`.
*Checked by the compiler.*

**CTR-5.** Contracts are checked at run time in every build, unless the implementation has proved that
a check always holds (CTR-8):

- The `requires` clauses are checked in order on entry.
- The `ensures` clauses are checked in order at each normal return.
- A failed check traps. The trap report names the clause and, for `requires`, the call site
  (ERR-11).
- A contract whose evaluation itself traps, for example by overflowing, also traps.

Because the checks stay in every build, a contract never makes behaviour depend on the build mode
(P10).

**CTR-6.** `ensures` describes normal returns only. When a function fails through its `fails`
channel, its `ensures` clauses are not checked and promise nothing.

**CTR-7.** A trait method's contracts apply to every implementation, and each implementation's
calls are checked against them. An implementation method must not declare contracts of its own.
*Checked by the compiler.*

Rationale: with substitutable implementations, an implementation could only weaken a
precondition or strengthen a postcondition. Checking that needs a prover. In version 0.1 the
trait's contracts are simply the contracts, for every implementation.

**CTR-8.** An implementation may omit a contract check that it has proved always holds. Omitting a
check never changes behaviour, except that a trap that cannot happen does not happen. A function
whose effects exclude `trap` may have contracts only if every check is proved. Version 0.1 of the
reference compiler proves none, so in practice such a function has no contracts. Static
verification arrives in tiers, beginning with the absence of run-time errors (TD-030).

**CTR-9.** Version 0.1 has no loop invariants, type invariants or quantifier syntax. A bounded
quantifier is written as a call to a library function over a view or range, such as
`items.all(fn (x: &u32) -> bool { return *x > 0; })`. The closure's effects must be at most
`[trap]` (CTR-2).

## 2. Holes

**HOL-1.** `todo()` and `todo("note")` are **holes** (SYN-39). A hole has type `never`, so it fits any
position (TYP-3).

**HOL-2.** A program with holes is checked completely. For each hole, the compiler reports:

- the type the hole's position expects;
- the effects allowed there, which are those of the enclosing function or closure;
- the names in scope, with their types;
- the hole's note.

These reports are notes, not errors (ARCHITECTURE §8.1).

**HOL-3.** Reaching a hole at run time traps, and the trap report includes the hole's note (ERR-11).

**HOL-4.** A hole is exempt from effect checking (EFF-5): it may appear in a function whose effects
exclude `trap`, so a model can sketch an `effects []` function and fill it in later. Checking
(`opc check`), testing (`opc test`) and running in the interpreter accept programs with holes. Every
build that produces an artifact (`opc build`) rejects them, so no released program can reach a
hole. *Checked by the compiler.*

**HOL-5.** *Informative.* The AI Interaction Protocol returns the hole reports of HOL-2 as structured
data, so a model asked to fill a hole receives the expected type, the allowed effects and the
names it may use (ARCHITECTURE §8.1).

## 3. Examples

**Example 1: `result` in a precondition.**

```opoka
// rejects: CTR-3
fn halve(x: u32) -> u32
    requires result <= x
{
    return x / 2;
}
```

**Example 2: a contract that would allocate.** Evaluating a contract must not change the program's
state.

```opoka
// rejects: CTR-2
fn copy_of(items: Span[u32]) effects [alloc, trap] -> Vec[u32] {
    var v: Vec[u32] = Vec.new();
    for x in items {
        v.push(*x);
    }
    return v;
}

fn first(items: Span[u32]) -> u32
    requires copy_of(items).len() > 0
{
    return items[0];
}
```

**Example 3: `old` outside `ensures`.**

```opoka
// rejects: CTR-4
fn bump(counter: &mut u32)
    requires old(*counter) < 100
{
    *counter += 1;
}
```

**Example 4: an implementation with contracts of its own.**

```opoka
// rejects: CTR-7
trait Stack {
    fn push(&mut self, value: u32) -> bool;
}

struct Fixed {
    items: [u32; 4],
    len: usize,
}

impl Stack for Fixed {
    fn push(&mut self, value: u32) -> bool
        requires self.len < 4
    {
        self.items[self.len] = value;
        self.len += 1;
        return true;
    }
}
```

**Example 5: holes in an unfinished program, accepted.** `effects []` is allowed around a hole
(HOL-4). The compiler reports that the hole must have type `u32`, may use no effects, and has
`data` in scope.

```opoka
// accepts
pub fn checksum(data: Span[u8]) effects [] -> u32 {
    return todo("fold the bytes into a CRC-32");
}

pub fn clamp(value: i32, low: i32, high: i32) -> i32
    requires low <= high
    ensures low <= result and result <= high
{
    if value < low {
        return low;
    }
    if value > high {
        return high;
    }
    return value;
}
```
