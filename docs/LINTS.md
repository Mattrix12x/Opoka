# Lints

A lint finds what the language allows and what is most likely not meant. `opc lint` runs them on programs that have no
errors, and `opc check` never mentions them: a program is accepted or not by the rules of the specification alone.

```
opc lint                   # the package that this directory is in
opc lint FILE...           # files
opc lint --fix             # apply every fix that is certain, then report what is left
opc lint --json            # one JSON object, with the same diagnostics as `opc check --json`
opc lint --strict          # warnings count as errors, for a check before something is merged
opc lint --off NAME        # or --warning NAME, --error NAME: another level for one lint
opc lint --list            # every lint with its level
```

The command ends with status 1 if something with the level `error` was found.

A manifest sets levels for a package, by the names in the headings below:

```toml
[lints]
missing_docs = "warning"
unused_variable = "error"
weak_reason = "off"
```

One declaration can say that a lint is wrong about it, with a reason (ATT-17):

```
@allow(always_traps, "this shows what the trap looks like")
```

A name that starts with `_` belongs to something that is meant to be unused.

## How sure they are

A lint that is wrong costs more than one that is silent, because an AI agent does what it is told. So each one speaks
only if it can show what it says. The last group follows the values of numbers through a function: it knows an interval
for each variable at each place, and what conditions and assertions say about it. It speaks if something is so for every
run that comes to a place, and is silent about what only may happen; the checks at run time are there for that. It does
not follow values into other functions, into memory that is borrowed, or into fields.

## What nothing uses

**LNT-1.** `unused_import`: nothing in the module names an import. An import of a trait counts as used if something
calls a method that has the name of one of its methods. Fix: the line goes, which is certain.

**LNT-2.** `unused_variable`: nothing reads a variable or a parameter; to give it a value is not to read it. Values that
do something when they end, such as the guard of a lock, are left alone, and so are the parameters of methods that a
trait asks for.

**LNT-3.** `needless_var`: a variable is declared with `var`, and nothing changes it or borrows it to change it. Fix:
`let`, which is certain.

**LNT-4.** `unused_item`: nothing that others can see, and neither `main` nor a test, leads to a private declaration. Two
functions that only call each other are both unused.

**LNT-5.** `needless_effect`: a function declares an effect that nothing in it has. Every caller then has to declare it
too. Fix: the shorter clause. It is certain for functions that only the package can call. For a `pub` function it needs a
decision, because a library may want to keep the right to do more later. Functions that a trait asks for are left alone,
as are functions with a hole.

**LNT-6.** `unreachable_code`: statements stand behind a `return`, a `break`, a loop without an end, or a call that never
comes back.

**LNT-17.** `deprecated`: something is used whose declaration has `@deprecated` (ATT-12). The message is what stands
there.

## What says more than it does

**LNT-7.** `needless_clone`: something with `Copy` is cloned. It is copied wherever it is used, so the call does nothing
more.

**LNT-8.** `needless_test`: `x == true` is `x`, and `while true` is `loop`. After a `loop` without `break` the compiler
knows that nothing comes, which it does not know after `while true`. Fix: the shorter form, which is certain.

**LNT-11.** `same_operands`: a comparison, a subtraction, a division, a logical or a bitwise operator has the same thing
on both sides. `x != x` for a float is left alone, because it asks whether `x` is a number.

**LNT-12.** `same_branches`: both branches of an `if` are the same.

**LNT-18.** `float_equality` (off): `==` or `!=` between floats, neither of which is the literal zero. Two ways to
calculate a number rarely give the same float.

## What hides something

**LNT-9.** `ignored_failure`: `catch _ => {}` throws a failure away. A comment in the block that says why nothing has to
happen is enough.

**LNT-15.** `weak_reason`: the reason of an `unsafe` block or implementation has fewer than three words. It should say
what makes sure that the rules hold which the compiler does not check there (UNS-2).

**LNT-16.** `hole`: a `todo` is left. A program with one runs until it comes there, and cannot be built (HOL-4).

**LNT-19.** `missing_docs` (off): a `pub` declaration has no comment above it.

## What is so in every run

**LNT-10.** `always_traps`: an index, a division, a sum, a shift, an assertion or a contract fails whenever it is
reached. An assertion in a test may be there to fail, and is left alone.

**LNT-13.** `endless_recursion`: every way through a function comes to a call of itself.

**LNT-14.** `known_condition`: a comparison is always true, or never, because of the type or because of what stands
before it, such as `n >= 0` for an unsigned `n`, or a second test of the same thing. Comparisons between two constants
are left alone: somebody has set a switch.
