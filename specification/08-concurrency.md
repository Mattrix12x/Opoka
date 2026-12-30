# 08. Concurrency

*Draft 0.1. Normative, except where marked informative. The examples in §9 are normative test
cases.*

A program without unsafe code cannot have a data race. Threads and tasks are structured by
default: a thread or task started in a scope finishes before the scope ends, so it may borrow from
the code around it (TD-125, TD-126). Atomics name their memory ordering at every operation, and the
memory model is RC11 (TD-013). The interpreter runs a test with threads in many orders, and reports
data races, orderings that are too weak and threads that wait for ever (chapter 14).

## 1. Threads

**CON-1.** A thread runs a function concurrently with the program's other threads, in the same address
space. Threads are created only by library functions: `spawn` of a `thread.Scope` (CON-6) and
`thread.spawn` (CON-7). A hosted implementation maps them to operating-system threads. A
freestanding program gets them from its platform library, or has none.

## 2. Send and Sync

**CON-2.** A type is `Send` if a value of it may be moved to another thread. It is `Sync` if a value of
it may be accessed through `&T` from several threads at once. `T` is `Sync` exactly when `&T` is
`Send`.

**CON-3.** The compiler implements `Send` and `Sync` automatically:

- A struct, enum, union, tuple, array or closure is `Send` (or `Sync`) when every part of it is. The
  parts of a closure are what it captures.
- The primitive types and function pointers are both.
- `&T` is `Send` when `T` is `Sync`, and `&mut T` is `Send` when `T` is `Send`.
- `Span[T]` is `Send` when `T` is `Sync`, and `SpanMut[T]` when `T` is `Send`.
- `static T` is `Send` and `Sync` when the data it views is `Sync`.
- `dyn Trait + Send` is `Send`, and `dyn Trait + Sync` is `Sync`. Without the addition, a trait object
  is neither.
- `Ptr[T]`, `PtrMut[T]` and borrowed closures (`&fn(..)`) are neither.
- A type built on `core.cell.Interior` is `Send` when its contents are, and is never `Sync`
  automatically.

A type's author can state `Send` or `Sync` the compiler did not derive only with
`unsafe("..") impl` (chapter 11).

**CON-4.** For the library types the language depends on:

| Type | Send when | Sync when |
|---|---|---|
| `Box[T]`, `Vec[T]`, `VecDeque[T]`, `Option[T]` | `T` is `Send` | `T` is `Sync` |
| `String` | always | always |
| `Atomic[T]` | always | always |
| `Mutex[T]` | `T` is `Send` | `T` is `Send` |
| `RwLock[T]`, `OnceLock[T]` | `T` is `Send` | `T` is `Send` and `Sync` |
| `Cell[T]` | `T` is `Send` | never |
| `Arc[T]` | `T` is `Send` and `Sync` | `T` is `Send` and `Sync` |
| `Rc[T]` | never | never |
| `Sender[T]`, `Receiver[T]`, `thread.JoinHandle[T]` | `T` is `Send` | `T` is `Send` |
| `task.Waker` | always | always |
| `task.Scope`, `task.JoinHandle[T]` | never | never |

**CON-5.** Values cross threads only where a signature requires `Send`:

- A function or closure given to a thread spawner must be `Send`, and so must its result.
- A value sent through a channel must be `Send`.
- A static's type must be `Sync` (MEM-30).

These are ordinary trait bounds, so the check is ordinary type checking. The diagnostic names the
part of the type that is not `Send`, such as the `Rc` inside a captured struct. *Checked by the
compiler.*

## 3. Structured threads

**CON-6.** A `thread.Scope` is a linear value (TYP-31). `Scope.new()` makes one, and only `s.wait()`
ends it, which returns when every thread of the scope has finished. `s.spawn(f)` starts a thread that
runs `f`. `s.spawn_with_result(f)` also gives a `JoinHandle[T]`, whose `join` waits for the thread and
returns what `f` returned. The signature

```
fn spawn[F: FnOnce() effects [block, E] + Send, effect E](&mut self in f, f: F) effects [alloc, trap, E]
```

makes the scope depend on what `f` borrows (MEM-24), so the ordinary borrow rules see the borrows of
every thread until `wait`. No program can lose a scope without waiting for it, so a thread may borrow
whatever outlives the scope. `defer { s.wait(); }` waits on every way out of a function (SYN-23). What
a thread waits for is no effect of the function that starts it: `wait` and `join` have `block`, and
`spawn` does not. *Checked by the compiler.*

Rationale: a function `scope(f)` that calls `f` with the scope would give the same guarantee. But then
every use is a closure in a closure, whose captures have to be written twice and are borrows of borrows,
and neither `return` nor `try` can leave the function from there (TD-125).

**CON-7.** `thread.spawn(f)` starts a thread that is not tied to a scope. `f` and its result must be
`Send`, and its parameter has the type `static F` (TYP-30), so it may not capture a borrow of anything
that can end. The call returns a `JoinHandle[T]` that may be joined or dropped; if it is dropped, the
thread goes on alone. When a hosted program's `main` returns, the process ends, and all its threads
with it. *Checked by the compiler.*

**CON-8.** A closure given to a spawner has no `fails` clause. A thread handles its failures itself,
or returns them as a `Result` value (ERR-7). A trap in any thread ends the whole process (ERR-12).

## 4. Data-race freedom

**CON-9.** A **data race** is two accesses to the same memory location from different threads, at
least one of them a write and at least one non-atomic, that are not ordered by happens-before
(CON-18). In a program without unsafe code, data races cannot occur:

- A shared borrow allows no writes except through `Interior` types, and those are not `Sync`
  unless they synchronise.
- An exclusive borrow is unique (MEM-13).
- Moving or sharing a value across threads requires `Send` or `Sync` (CON-5).

Unsafe code that causes a data race has undefined behaviour (CON-19).

## 5. Tasks

**CON-10.** A **task** is a run of a function with the `suspend` effect (EFF-16). Every call to a
function with `suspend` is the operand of `await`, so each point where the current task may pause
is marked, as each failure point is marked by `try`. `await` whose operand contains no such call is
an error. A function with `suspend` can only be called, and awaited, by another function with
`suspend` (EFF-6). `main`, tests, functions with the C calling convention and handlers cannot have
`suspend`, because nothing that calls them can wait. *Checked by the compiler.*

**CON-25.** What a task needs after a pause lies in its **frame**: every local variable and temporary
that is still used. The frame of a function has the frames of the functions that it awaits in it, so
a task needs one block of memory, whose size the compiler knows, and awaiting allocates nothing.
Therefore:

- The compiler has to know which function an `await` waits for. A function pointer, a borrowed closure
  `&fn(..)` and a method of a trait object cannot have `suspend`. A type parameter with a bound can,
  as in `F: Fn() effects [suspend]`.
- A function cannot await a run of itself, directly or through others. Such a run belongs into a task
  of its own (CON-11).

*Checked by the compiler:* the first when the function is checked, the second too, unless generic
parameters are involved; then it is found when code is made of the function.

**CON-11.** Task concurrency is structured in the same way as threads. A `task.Scope` is a linear value:
`await Scope.new()` makes one in a task, `s.spawn(f)` and `s.spawn_with_result(f)` start tasks, where
`f` is a closure with `suspend`, and only `await s.wait()` ends it, when all of its tasks have ended. So
the tasks may borrow from the code around the scope. *Checked by the compiler.*

**CON-12.** Opoka has no built-in runtime. An **executor** is a part of a library. `task.run(f)`, of
`std.task`, runs a closure with `suspend` from code without `suspend`, on the thread that calls it, with
all tasks that it starts. It has `block` and the closure's other effects. Its tasks run one at a time,
and another one goes on only where one waits, so what they share needs no lock.
`await task.blocking(f)` runs `f`, which may block or take long, on a thread of its own, while other
tasks go on.

`core.task` has what every executor is made of: `layout`, `begin` and `resume` for frames, and the
`Waker`, by which any thread tells the executor of a task that it may be able to go on. `task.waker()`
and `task.pause()` are the same for each executor, so whatever waits by them runs in all of them. An
executor needs no system (TD-126).

**CON-13.** Nothing checks whether what a task keeps over an `await` is `Send`. So an executor resumes a
run only on the thread that has begun it. This belongs to the guarantee for `core.task.resume`, which is
unsafe. A `task.Scope` and its handles are not `Send` either. A program may have an executor on each of
its threads, and a waker works between them. Version 0.1 has no executor that moves tasks from one
thread to another.

**CON-14.** Version 0.1 has no implicit cancellation. A task runs until it returns. A task that should
stop early looks at a flag, or receives from a channel.

**CON-26.** A type marked `@must_not_suspend("reason")` has values that may not be there while a task
waits. In the library these are `MutexGuard`, `ReadGuard` and `WriteGuard`. Where a task may pause, no
variable and no temporary of the function may hold such a value, or anything that has one in it, on
any way to that place. A type parameter is not looked at. *Checked by the compiler.*

Rationale: a task that waits for a lock holds up its whole thread, and with it the task that has the
lock and that could release it only after its own pause. No test finds this unless both meet.

## 6. Atomics and the memory model

**CON-15.** `Atomic[T]` (TYP-25) provides these operations:

- `load`, `store` and `swap`;
- `compare_exchange` and `compare_exchange_weak`;
- for integers, `fetch_add_wrapping`, `fetch_sub_wrapping`, `fetch_and`, `fetch_or`,
  `fetch_xor`, `fetch_max` and `fetch_min`;
- for `bool`, `fetch_and`, `fetch_or` and `fetch_xor`.

Each operation takes its memory ordering as an argument. There is no default ordering. Atomic
arithmetic wraps, and the method names say so.

`compare_exchange(expected, value, success, failure)` stores `value` if the content is `expected`,
and returns the content before. Otherwise it stores nothing and fails with the content that it found
(chapter 07). It takes an ordering for each of the two cases. `compare_exchange_weak` does the same,
and it may also fail although it found `expected`, so it belongs in a loop. *Checked by the compiler.*

**CON-16.** The orderings are `relaxed`, `acquire`, `release`, `acq_rel` and `seq_cst`. There is no
`consume`. Each operation allows only some of them:

| Operation | Allowed orderings |
|---|---|
| `load` | `relaxed`, `acquire`, `seq_cst` |
| `store` | `relaxed`, `release`, `seq_cst` |
| read-modify-write | all five |
| `compare_exchange`, on failure | `relaxed`, `acquire`, `seq_cst` |

An ordering argument must be a compile-time constant. *Checked by the compiler.*

**CON-17.** `atomic.fence(o)`, from the module `core.atomic`, is a fence with ordering `o`, which may
be `acquire`, `release`, `acq_rel` or `seq_cst`. `atomic.compiler_fence(o)` restricts only the
compiler's reordering. It emits no instruction, and it exists for signal and interrupt handlers on
the same thread.

**CON-18.** The memory model is RC11, as defined by Lahav, Vafeiadis, Kang, Hur and Dreyer,
"Repairing Sequential Consistency in C/C++11" (PLDI 2017). Opoka's atomic operations and fences are
RC11's operations with the same orderings, and Opoka's other memory accesses are RC11's non-atomic
accesses.

*Informative summary:*

- Happens-before is the transitive closure of program order and synchronises-with.
- A release operation synchronises with an acquire operation that reads its value, and fences
  extend this.
- Each location has a single modification order that every thread's reads respect.
- `seq_cst` operations have one total order.
- RC11 requires the union of program order and reads-from to be acyclic, which excludes
  "out-of-thin-air" values. The cost of compiling relaxed accesses under that rule depends on the
  target, and each backend documents it.
- A release operation also synchronises with an acquire operation that reads the value of a
  read-modify-write, if a chain of such operations leads from one to the other. A later plain store of
  the same thread is not part of the chain, as in C++20.

**CON-19.** A data race (CON-9) has undefined behaviour. So does accessing one location both atomically
and non-atomically, or with atomic operations of different sizes, unless the accesses are ordered
by happens-before. Such programs need unsafe code.

**CON-20.** Volatile accesses (chapter 11) are not atomic and do not synchronise. They are for
devices, not for communication between threads.

## 7. Message passing and locks

**CON-21.** `channel[T](capacity)`, of `std.sync`, returns a `(Sender[T], Receiver[T])`. Both ends can be
cloned, and are `Send` when `T` is.

- `send` moves a value into the channel. It waits while the channel is full, and returns `false`,
  destroying the value, once every receiver has been destroyed.
- `receive` returns `Option[T]`. It waits until a value arrives, and returns `Option.none` once
  every sender has been destroyed and the channel is empty. `try_receive` does not wait.
- Each send happens-before the receive that takes its value.
- A capacity of 0 makes every send wait for a matching receive.

**CON-22.** `Mutex[T].lock` waits for the lock and returns a `MutexGuard[T] in self`. The guard gives
exclusive access to the value through `Deref` and `DerefMut` (TYP-38). The lock is released when
the guard is destroyed, and each unlock happens-before the next lock. There is no lock poisoning:
a thread cannot stop while holding a lock without ending the process (ERR-12), so a released lock
always guards a consistent value. `RwLock`, `Condvar`, `OnceLock` and `Barrier` follow the same pattern.

**CON-23.** `Arc[T]` shares ownership between threads with an atomic reference count. `Rc[T]` does the
same within one thread and is neither `Send` nor `Sync` (CON-4).

## 8. Shared static state

**CON-24.** Shared mutable state that safe code may use is a `static` of a `Sync` type, such as
`Atomic[u64]` or `Mutex[Table]` (MEM-30, MEM-31). Version 0.1 has no thread-local storage.

## 9. Examples

**Example 1: a non-Send value captured by a thread.** `Rc` counts references without atomics.

```opoka
// rejects: CON-5
use alloc.rc.Rc;
use std.thread.Scope;

fn share(count: Rc[u32]) effects [alloc, block, trap] {
    var s: Scope = Scope.new();
    s.spawn(fn [count] () {
        let _ = *count + 1;
    });
    s.wait();
}
```

**Example 2: two threads with exclusive access to one variable.** The scope lasts until `wait`, and the
first thread's borrow with it.

```opoka
// rejects: MEM-13
use std.thread.Scope;

fn race() effects [alloc, block, trap] {
    var total: u64 = 0;
    var s: Scope = Scope.new();
    s.spawn(fn [&mut total] () {
        *total += 1;
    });
    s.spawn(fn [&mut total] () {
        *total += 1;
    });
    s.wait();
}
```

**Example 3: disjoint halves, accepted.** `split_at_mut` returns two views that do not overlap
(MEM-14).

```opoka
// accepts
use std.thread.Scope;

fn double_all(values: SpanMut[u32]) effects [alloc, block, trap] {
    let (left, right) = values.split_at_mut(values.len() / 2);
    var s: Scope = Scope.new();
    s.spawn(fn [left] () {
        for v in left {
            *v *= 2;
        }
    });
    s.spawn(fn [right] () {
        for v in right {
            *v *= 2;
        }
    });
    s.wait();
}
```

**Example 4: an ordering a load cannot have.**

```opoka
// rejects: CON-16
use core.sync.Atomic;
use core.sync.Ordering;

fn peek(flag: &Atomic[bool]) effects [] -> bool {
    return flag.load(Ordering.release);
}
```

**Example 5: an unmarked suspension point.**

```opoka
// rejects: CON-10
fn fetch(id: u32) effects [io, suspend] -> u32 {
    return id;
}

fn fetch_two() effects [io, suspend, trap] -> u32 {
    let a: u32 = fetch(1);
    let b: u32 = await fetch(2);
    return a + b;
}
```

**Example 6: a thread without a scope that borrows.** Nothing would keep `config` alive for the thread.

```opoka
// rejects: TYP-3
use std.thread;

fn background(config: &u32) effects [alloc, trap] {
    let _ = thread.spawn(fn [config] () {
        let _ = *config;
    });
}
```

**Example 7: a thread that nobody waits for.** The scope is linear, so the function has to consume it.

```opoka
// rejects: TYP-31
use std.thread.Scope;

fn forget() effects [alloc, trap] {
    var s: Scope = Scope.new();
    s.spawn(fn () {
    });
}
```

**Example 8: tasks, accepted.** Both tasks borrow `log`, and wait at the same time.

```opoka
// accepts
use core.cell.Cell;
use core.time.Duration;
use std.task;
use std.task.Scope;

fn both() effects [alloc, block, io, trap] -> u32 {
    let log: Cell[u32] = Cell.new(0);
    task.run(fn [&log] () {
        var s: Scope = await Scope.new();
        for n in 1..=2_u32 {
            s.spawn(fn [log, n] () {
                await task.sleep(Duration.from_millis(10));
                log.set(log.get() + n);
            });
        }
        await s.wait();
    });
    return log.get();
}
```

**Example 9: a lock that is held while a task waits.** Another task that wants the lock would hold up
the thread, so that this one could never release it.

```opoka
// rejects: CON-26
use std.sync.Mutex;
use std.sync.MutexGuard;
use std.task;

fn slowly(total: &Mutex[u32]) effects [block, suspend, trap] {
    var guard: MutexGuard[u32] = total.lock();
    *guard += 1;
    await task.yield_now();
}
```

**Example 10: a callee that is only known when the program runs.** Nothing says how large its frame is.

```opoka
// rejects: CON-25
fn call(f: fn() effects [suspend]) effects [suspend] {
    await f();
}
```

**Example 11: a function that awaits itself.** Its frame would have to be in itself.

```opoka
// rejects: CON-25
use std.task;

fn count_down(n: u32) effects [suspend, trap] {
    await task.yield_now();
    if n > 0 {
        await count_down(n - 1);
    }
}
```
