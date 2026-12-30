# The optimiser

`opc build --release` makes a program faster and changes nothing that it does. The work is done on LIR
(`docs/IR.md`), so it knows what Opoka's types guarantee and serves both backends.

```
LIR ──► [profile] ──► opoka-opt ──► LIR ──► LLVM (Clang)  or  Cranelift ──► machine code
                       │     ▲
                decisions   policy, rules with proofs
```

| Command | What it does |
|---|---|
| `opc build --release FILE` | optimises, then lets LLVM make the code if there is a `clang`, else Cranelift |
| `opc emit --release FILE` | shows the optimised LIR |
| `--backend llvm`, `--backend cranelift`, `--cpu NAME` | choose who makes the code, and for which processor |
| `--decisions FILE`, `--policy FILE` | write down every choice, and take choices from such a file (§5) |
| `opc rules FILE`, `--rules FILE` | prove rewrite rules, and use them (§2) |
| `--profile-to FILE`, `--profile FILE` | make a program that counts, and use its counts (§6) |
| `--without PASS` | leaves out a pass, to see what it is good for |
| `opc emit --llvm FILE` | shows what LLVM gets |

## 1. Passes

Each function is optimised after those that it calls (`calls.rs`). Those that do not call each other form a group, which is
done on all processors at once; none of them sees what the others become, so the result is always the same (TD-173). For each
function the
passes run in this order, again and again until nothing changes, which takes two or three rounds for nearly
all. `ranges` takes longest, so from the third round on it runs only if there is something new that it could decide. In tests and debug builds everything is verified after each pass. No pass depends on another one: the
random tests leave some out.

| Pass | What it does |
|---|---|
| `inline` | puts functions in the place of calls: small ones always, larger ones if they are called once or if a function is handed over; rare code stays apart |
| `simplify` | one walk from the entry: calculates numbers, applies rules (§2), reuses what every way has calculated, joins addresses, reads constant data, turns calls through known pointers and tables into direct ones, and knows behind a branch what it has tested |
| `flow` | makes the graph simpler: branches with one way, empty blocks, parameters that always get the same, choices instead of short branches |
| `thread` | leads a way past a test that it has already decided, as for the flag of an `Option` |
| `hoist` | calculates once before a loop what is the same in each round |
| `memory` | removes loads of what is known and stores that nobody reads (§4), also where a struct is written by its fields and moved by whole words, uses constant arrays in place, and moves allocations that nobody else can know into the stack frame |
| `ranges` | removes checks that cannot fail (§3), and uses cheaper operations where numbers are small |
| `dead` | removes what nobody needs |
| `guard` | once at the end: makes the checks of a loop before it, for all rounds at once (§3) |
| `repeat` | once at the end: puts a small function that calls itself into itself, twice at most |

After the last function, functions and data that nothing uses are removed, and what each function may do is
worked out again (TD-078).

Passes that copy blocks (`thread`, `guard`) would have to repair SSA form. They do not: `thread::share` keeps the
values that leave such a block in slots, the block is copied, and `promote`, which every function goes through anyway,
turns the slots into values again (TD-081).

## 2. Rules, and why they are right

Rewrite rules are data, in `crates/opoka-opt/rules.txt`:

```
sub-of-sum: (sub (add x y) y) => x
urem-power: (urem x C) => (and x {C - 1}) if power(C)
reduce-uext-more: (reduce:R (uext x:S)) => (reduce x) if R < S
```

**A rule is only used with a proof.** `opc rules` writes the question "is there a number for which this is
wrong?" for each combination of widths from 8 to 128 bits and each comparison that `?P` stands for, and asks
the solver Z3. The rule is right if the answer is no every time. The proof covers when an operation is
undefined: the replacement has to be defined wherever the pattern is. `rules.proved` records which text was
proved, by a fingerprint, and `cargo test` fails if a rule has changed since. Independently of the solver,
the tests try all numbers of 8 bits.

This is what makes rules from elsewhere safe, from a person or from a language model:

```
$ cat mine
avg: (add (and x y) (lshr (xor x y) 1)) => (lshr (add x y) 1)
$ opc rules mine
avg: wrong for i8: v0 = 73, v1 = 189
$ opc build --release --rules mine program.op
opc: mine: the rule `avg` is not used, because it is wrong for i8: v0 = 73, v1 = 189
```

What rules cannot say is written in Rust (`simplify.rs`: pointers, addresses, floats, operations with two
results) and tested like all the rest (§8).

## 3. Checks that cannot fail

Opoka checks every index and every sum, in optimised programs too. The way to make them cheap is to prove
that most of them hold, once, while compiling (`ranges.rs`):

- **Bounds.** Each number has a smallest and a largest value, read with and without a sign. They come from
  facts, operations and branches. In loops they grow until they are stable, and stop first at the numbers
  that the value is compared with.
- **Which of two is smaller.** A small prover shows "a is at most b + c" from sums, minimums, what branches
  have tested, and by induction for what changes in a loop. In `for i in 0..n { … v[i] … }` it shows `i < n`:
  it holds for 0, and if it holds in one round and `i` is not the last number, it holds in the next.
- **Counters.** `count += 1` in a loop cannot overflow if `count` is never more than the loop's index.

A check that holds becomes `true`, and `simplify` and `flow` remove the branch and the code that reports.

What cannot be shown stays, but not always inside the loop. In

```
for j in 0..n {
    c[i * n + j] += x * b[k * n + j];
}
```

nobody can show that `i * n + j` is an index of `c`: that depends on how long `c` is. But if it is one for the last
`j`, then it is one for all before it. So `guard` puts one test in front of the loop, `i * n + (n - 1) < c.len()`
and the same for `b`, and behind it a copy of the loop without checks. If the test fails, the loop runs as it was
written, so that a trap comes in the same round, with the same message, after the same work. Without checks inside,
LLVM can use vectors.

## 4. What memory holds

`alias.rs` divides memory into objects: the slots of the function, what is behind each parameter, what `malloc`
has just given, and everything outside. A pointer has the set of objects that it can lead to. An object to
which no pointer has been stored or given to someone who keeps it cannot be reached in any other way.
Every function gets a **summary** for its callers: through which parameters it reads and writes, which
pointers it keeps, and whether it touches anything else. `&mut T` and `&T` arrive as `noalias` and `readonly`,
which is why Opoka's programs tell their optimiser more than C's do.

`memory.rs` then follows each cell, an address with a type. A load whose value is known on every way is
removed. If only a rare way does not know it, or the first way into a loop, it is loaded there instead. So the
length, the capacity and the pointer of a `Vec` stay in registers while a loop pushes, and only the rare growth
goes through memory.

A load that moves to another place may now run where it did not run before, and there its memory may be one that nothing
has written yet. So it loses its promise about that and says `unwritten` (`docs/IR.md` §2).

## 5. Choices, and where AI can help

For most questions the optimiser has an answer that is always right. For some it only has a rule of thumb: is it
worth it to inline this call? Each such choice has a key, an answer and a reason, and `--decisions` writes them
down:

```
inline core.fmt.format_int into core.fmt.write_operand[u32] at 110:9 = no  // 102 of at most 50 operations
```

Such a file is a **policy**. With `--policy`, answers that differ from the usual ones are taken, by whoever they
were given. That is safe because the optimiser only asks where every answer is right: **a policy chooses, and
never transforms** (P13). A wrong, old or malicious policy can make a program slower or larger. Answers that are
none, and keys that the program does not have, are reported and ignored.

So there are two places where a model can take part, and neither has to trust it:

| A model proposes | What decides |
|---|---|
| rewrite rules | a proof for all numbers, or the rule is refused with a counterexample |
| decisions | measurement: `benchmarks/tune.py --ask COMMAND` gives any program the source, the decisions and the times so far, and keeps what is faster |

`tune.py` also searches without a model. For the kernel `text` it found a policy that takes 15 % less time in 25
tries, with the same output each time. Live runs with models are not part of this phase: they are blocked by the
maintainer's decision about budgets, and the interface is tested with a program that answers nonsense.

## 6. Profiles

A program that is built with `--profile-to FILE` counts how often each block runs and writes that to the file
when `main` returns. The next build with `--profile FILE` knows which code is rare and which way branches go:
rare code is kept out of the way of the rest, is not inlined, and tells the backend. A profile belongs to one
version of a program, and another one is refused. Like every hint, it changes no result.

## 7. The backends' part

| | Cranelift | LLVM |
|---|---|---|
| Used for | builds without `--release`; release builds without a Clang | release builds |
| Gets | LIR | the same LIR as LLVM IR in text (`opoka-codegen-llvm`) |
| Does itself | choice of instructions, registers, local simplification | the same, and vectors, unrolled loops, scheduling |

LLVM IR has values that are no numbers (`undef`, `poison`), and flags that make them. Opoka's have none: every
value is a number, so nothing is written with `nsw`, `nuw` or fast floats, and shifts and conversions say what
LIR says. What a load may read before anything has written it goes through `freeze`, and everything else is
`noundef`. Facts become `noalias`, `readonly`, `nonnull`, `dereferenceable`, `align`, `!range` and `!invariant.load`.

## 8. How this is tested

| What | How much |
|---|---|
| The 172 rules hold for all numbers of 8 to 128 bits | proved by Z3; all numbers of 8 bits tried |
| Bounds contain every result, for all operations on 8 bits | 60 million results in each run of the tests |
| **Random functions** with loops, checks, memory in all its forms, structs in pieces, calls and recursion do the same before and after, in the interpreter of LIR, which also finds everything undefined | 400 modules in each run of the tests; 438,000 modules so far |
| The same test finds planted mistakes | 31 of 34 in analyses and passes. The other three turned out to change nothing, and two of them led to conditions that were not needed |
| All test programs do the same before and after, verified after each pass | 130 tests |
| All programs do the same in the interpreter, unoptimised, and optimised by each backend | `opoka-driver/tests/programs.rs` |
| Random Opoka programs agree with Rust, the interpreter and all three kinds of machine code | `tests/tools/behaviour.py` |
| Every operation of LIR gives the same through LLVM, Cranelift, the interpreter and Rust | 699 operations, 286,510 inputs |
| Each pass achieves what it is for | `opoka-opt/tests/passes.rs` |

## 9. What it is worth

13 kernels on 2026-12-23, geometric mean of the times against C by Clang 18 with `-O3`. Since phase 12 the last line is 0.96, and
[PERFORMANCE.md](PERFORMANCE.md) has the other languages, too:

| Opoka, with all checks | Time |
|---|---:|
| `opc build` | 2.84 |
| `--release` with Cranelift | 1.37 |
| LLVM without our optimiser | 1.14 |
| `--release` with LLVM | **1.09** |

And with each pass left out, by Cranelift. The times vary by about 5 % from run to run, so a mean near 1 says that
a pass hardly matters for these programs:

| Without | All kernels | Those that it matters for |
|---|---:|---|
| `inline` | 1.68 | `matrix` 6.4, `text` 3.9, `tokens` 3.1, `table` 2.4, `sieve` 2.0 |
| `memory` | 1.12 | `crc` 3.9, `matrix` 1.4 |
| `thread` | 1.03 | `tokens` 1.6 |
| `ranges` | 1.02 | `matrix` 1.4, `sort` 1.1, `sieve` 1.1 |
| `repeat` | 1.02 | `calls` 2.1 |
| `simplify`, `flow` | 1.01 | `tokens`, `table` 1.2; the rest is done by Cranelift too |
| `guard` | 1.00 | `matrix` 1.4 |
| `hoist` | 1.00 | `matrix`, `sieve` 1.1; the rest is done by Cranelift too |
| `dead` | 0.99 | `tokens` 1.2; what is left behind costs little time |

So inlining matters most by far, because the library consists of small functions, and most passes decide a few
programs and leave the others as they are. A check that always holds is cheap for a processor that guesses
branches. What makes checks expensive is that they stop vectors and keep values from staying in registers.

A profile is worth nothing on average and 16 % for `text`, where much code is rare. Optimising a small program with the
library that it uses takes 0.2 to 0.3 s, and LLVM about as long again.

## 10. What the directive asked to investigate

| Topic | Result |
|---|---|
| Constant folding, constant propagation | `simplify` with one definition of LIR's arithmetic (`fold.rs`), which the interpreter shares; constants through branches and loops by `ranges` and `thread` |
| Dead-code elimination | `dead`, dead stores in `memory`, unused functions and data |
| Common subexpression elimination | `simplify`: over all blocks that a calculation dominates |
| Function inlining | `inline`, `repeat`, decisions with a log |
| Loop unrolling | left to LLVM: without it, `bodies` takes 292 ms instead of 200. Recursion is unrolled here, because LLVM does not |
| Loop vectorisation, SIMD | LLVM does it from our LIR; `--cpu` says which vectors there are. Checks inside of a loop make it hard, so `ranges` and `guard` come first. `matrix` takes 170 ms with the vectors of every x86-64 processor and 114 ms with those of this machine |
| Register allocation, instruction selection | the backends' part (§7) |
| Escape analysis | `alias.rs`; allocations move into the stack frame |
| Alias analysis | `alias.rs`, with facts from borrows and summaries of functions |
| Devirtualisation | calls through tables and closures that are known become direct calls and can be inlined |
| Link-time and whole-program optimisation | all modules and the library become one module of LIR before anything is optimised, so there is nothing left to do at link time |
| Interprocedural analysis | effects (TD-078), summaries of memory, rare functions |
| Profile-guided optimisation | §6 |
| Cache-aware optimisation | rare code is moved away from the rest. The order of loops and the layout of data are not changed: see below |
| AI-assisted optimisation | §5 |

**Cache-aware optimisation** beyond that was looked at and left out. Exchanging loops can be worth more than all
the rest: the product of two matrices takes 456 ms with its loops in the order of a textbook, and 170 ms in the order of
the kernel. But it needs a proof that no round depends on another one, which the checks inside of such loops
make hard, and the programmer, or the model that writes the program, can choose the right order at no cost.
Reordering the fields of structs is allowed by the language (MEM-32 leaves the layout open) and is worth trying
with profiles of real programs, which do not exist yet.

## 11. Limits

- Bounds are intervals. There is no arithmetic with products of unknown numbers, and nothing about contents of
  memory, such as "every element of this array is below n".
- Loops keep their shape: they are not turned around, exchanged, split or unrolled here. LLVM does some of it.
- A check that stays also stops LLVM from using vectors for its loop.
- Floats are only simplified where the result is exactly the same.
- Atomic operations and fences are never moved or removed.
- Functions that call each other in a circle are never inlined into one another, and know nothing about each
  other's memory.
- `--profile` belongs to one version of a program: a change of any function makes it useless.
