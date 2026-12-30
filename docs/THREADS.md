# Threads, locks, channels and tasks in Opoka

This continues [GUIDE.md](GUIDE.md) for programs that do several things at once. All programs here are tested.

- To **calculate** on several processors, use threads in a `Scope` (§1).
- To **wait** for many things at once, use tasks (§3). They take turns on one thread, so they need no locks.

## 1. Threads

```opoka
use std.sync.Mutex;
use std.sync.channel;
use std.thread;
use std.thread.JoinHandle;
use std.thread.Scope;

fn add(values: Span[u64]) -> u64 {
    var sum: u64 = 0;
    for v in values {
        sum += *v;
    }
    return sum;
}

/// The threads of a scope may borrow what is around it, because `wait` ends the scope after all of them.
fn sum_of(values: Span[u64]) effects [alloc, block, trap] -> u64 {
    let (left, right) = values.split_at(values.len() / 2);
    var s: Scope = Scope.new();
    let first: JoinHandle[u64] = s.spawn_with_result(fn [left] () -> u64 {
        return add(left);
    });
    let second: u64 = add(right);
    let sum: u64 = first.join() + second;
    s.wait();
    return sum;
}

/// What several threads change is in a `Mutex`.
fn count_words(texts: Span[str]) effects [alloc, block, trap] -> usize {
    let total: Mutex[usize] = Mutex.new(0);
    var s: Scope = Scope.new();
    for text in texts {
        let mine: str = *text;
        s.spawn(fn [mine, &total] () {
            let words: usize = mine.split(' ').count();
            // `lock` waits, and gives access to the value until the end of the statement.
            *total.lock() += words;
        });
    }
    s.wait();
    return total.into_inner();
}

/// A channel gives each value to one of those who receive. When every sender is gone, `receive` gives `Option.none`.
fn sum_of_squares(numbers: u64) effects [alloc, block, trap] -> u64 {
    let (jobs, inbox) = channel[u64](8);
    let (results, outbox) = channel[u64](8);
    for _ in 0..3_u32 {
        let (mine, out) = (inbox.clone(), results.clone());
        // A thread without a scope owns all that it uses.
        let _ = thread.spawn(fn [mine, out] () {
            loop {
                let n: u64 = mine.receive() orelse break;
                let _ = out.send(n * n);
            }
        });
    }
    let feeder: JoinHandle[()] = thread.spawn(fn [jobs, numbers] () {
        for n in 1..=numbers {
            let _ = jobs.send(n);
        }
    });
    // This sender is not needed, and the loop below would wait for it.
    let _ = results;
    var sum: u64 = 0;
    loop {
        sum += outbox.receive() orelse break;
    }
    feeder.join();
    return sum;
}

@test
fn threads_work() effects [alloc, block, trap] {
    assert(sum_of([1_u64, 2, 3, 4, 5].span()) == 15);
    assert(count_words(["one two", "three four five"].span()) == 5);
    assert(sum_of_squares(10) == 385);
}
```

## 2. What is different from Rust

1. A scope is a value and no function: `var s: Scope = Scope.new();`, then `s.spawn(..)`, and at the end `s.wait();`.
   Without `wait`, the program does not compile. If the function can leave earlier, write `defer { s.wait(); }` after
   `Scope.new()`.
2. A closure names what it takes: `[x]` moves or copies, `[&x]` and `[&mut x]` borrow. Inside, a borrowed one is a
   borrow: `*x`. No clause for effects is needed.
3. `lock()`, `read()`, `write()` and `join()` give the value itself. There is no poisoning and nothing to unwrap.
4. `let _ = guard;` gives the lock back at once, and `let _ = sender;` ends a sender. There is no `drop(x)`.
5. `send` gives `false` if no receiver is left, so write `let _ = tx.send(x);`. `receive` gives an `Option`.
6. `thread.spawn(f)` is for a thread that may run for longer than the function: it borrows nothing. Share with it through
   `Arc`: `let mine: Arc[Mutex[u32]] = shared.clone();`.
7. What waits has the effect `block`, and what starts something `alloc` and `trap`.
8. A static can be shared: `static TOTAL: Mutex[u32] = Mutex.new(0);`, `static NEXT: Atomic[u64] = Atomic.new(1);`.
   An `Atomic` needs an order for each access, such as `NEXT.fetch_add_wrapping(1, Ordering.relaxed)`.

## 3. Tasks

```opoka
use core.cell.Cell;
use core.time.Duration;
use std.task;
use std.task.JoinHandle;
use std.task.Scope;

/// A function that can pause has the effect `suspend`, and each call of one is marked with `await`.
fn answer(id: u64) fails u64 effects [alloc, io, suspend, trap] -> u64 {
    await task.sleep(Duration.from_millis(10 - id));
    if id == 0 {
        fail 404;
    }
    return id * 100;
}

/// Both answers are waited for at the same time. `try` comes before `await`.
fn sum(a: u64, b: u64) fails u64 effects [alloc, io, suspend, trap] -> u64 {
    var s: Scope = await Scope.new();
    defer {
        await s.wait();
    }
    let first: JoinHandle[Result[u64, u64]] = s.spawn_with_result(fn [a] () -> Result[u64, u64] {
        let n: u64 = await answer(a) catch e => return Result.err(e);
        return Result.ok(n);
    });
    let second: u64 = try await answer(b);
    match await first.join() {
        Result.ok(n) => {
            return n + second;
        }
        Result.err(e) => {
            fail e;
        }
    }
}

/// Tasks take turns on one thread, so they can change what they share without a lock.
fn count(names: usize) effects [alloc, block, io, trap] -> usize {
    let done: Cell[usize] = Cell.new(0);
    task.run(fn [&done, names] () {
        var s: Scope = await Scope.new();
        for _ in 0..names {
            s.spawn(fn [done] () {
                await task.yield_now();
                done.set(done.get() + 1);
            });
        }
        await s.wait();
    });
    return done.get();
}

@test
fn tasks_work() effects [alloc, block, io, trap] {
    let good: u64 = task.run(fn () -> u64 {
        return await sum(1, 2) catch e => e;
    });
    assert(good == 300);
    let bad: u64 = task.run(fn () -> u64 {
        return await sum(1, 0) catch e => e;
    });
    assert(bad == 404);
    assert(count(1000) == 1000);
}
```

1. `task.run(f)` runs a function with `suspend` from one without, such as `main`, and returns its result. It comes back
   when `f` and all tasks that it has started have ended.
2. Another task goes on only at an `await`. What blocks (`lock`, `receive`, reading a file) or calculates for long holds
   up all of them: `let n: u64 = await task.blocking(fn [x] () -> u64 { return slow(x); });` runs it on a thread.
3. No lock for threads may be held at an `await`. End the guard before: `let n: u32 = *total.lock();`, then `await`. For a
   change that has to wait in the middle, there is `task.Mutex`: `var t: task.MutexGuard[u32] = await total.lock();`.
4. Nothing is cancelled. A task that should stop early looks at a `Cell[bool]`.
5. A function with `suspend` cannot be called through a function pointer or a trait object, and cannot await itself. Give
   it to a function as `F: FnOnce() effects [suspend, E] -> T`, and let a new task do what would be a recursion.
6. To wait for something of your own, give `await task.waker()` to whoever knows when it is there, who calls
   `w.wake()` on any thread. Then pause until it is there: `while not ready.get() { await task.pause(); }`.

## 4. What there is

- `std.thread`: `Scope` with `new() spawn(f) spawn_with_result(f) wait()`; `JoinHandle` with `join() is_finished()`;
  `thread.spawn(f)`, `thread.sleep(d)`, `thread.yield_now()`, `thread.available_parallelism()`
- `std.sync`: `Mutex` with `new(x) lock() try_lock() get_mut() into_inner()`; `RwLock` with `read()` and `write()` in
  place of `lock()`; `Condvar` with `wait(guard) wait_while(guard, f) wait_while_for(guard, d, f) notify_one()
  notify_all()`; `OnceLock` with `get() get_or_init(f) set(x)`; `Barrier` with `new(n) wait()`; `channel(capacity)` with
  `send(x)`, `receive()`, `try_receive()`
- `alloc.arc.Arc` and, for one thread, `alloc.rc.Rc`: `new(x) clone()`, `*a`, and as functions of the type `Arc.ptr_eq(&a, &b)`,
  `Arc.strong_count(&a)`, `Arc.get_mut(&mut a)`, `Arc.into_inner(a)`, `Arc.make_mut(&mut a)`; `Arc.downgrade(&a)` gives a
  `Weak`, which does not keep the value, and `w.upgrade()` an `Option[Arc[T]]`
- `core.sync.Atomic`: `load(o) store(x, o) swap(x, o) fetch_add_wrapping(n, o) compare_exchange(old, new, o, o)`, with
  `Ordering.relaxed`, `acquire`, `release`, `acq_rel` or `seq_cst`; `core.cell.Cell`: `new(x) get() set(x)`
- `std.task`: `task.run(f)`, `Scope` as for threads, but `await Scope.new()`, `await s.wait()` and `await h.join()`;
  `task.sleep(d)`, `task.yield_now()`, `task.blocking(f)`, `task.waker()` with `wake()`, `task.pause()`
- between tasks: `task.channel[T](capacity)` with `await sender.send(x)`, `await receiver.receive()`, `try_receive()` and
  `await receiver.receive_for(d)`, which fails with `task.TimedOut`; `task.Semaphore`: `new(n) acquire()`, where the
  `Permit` from `await gate.acquire()` is given back when it ends
- `core.time.Duration`: `from_secs(n) from_millis(n) from_micros(n) as_millis() as_secs_f64()`

## 5. Finding mistakes

`opc test` runs each test that starts threads in 64 orders, and says which one goes wrong. It reports a data race even
if the two accesses were far apart, an order of an atomic that is too weak, and threads that wait for each other for
ever, with what each of them is doing:

```text
crosswise.both goes wrong if its threads run in another order; `--order 24` repeats it:
test crosswise.both ... FAILED
the program is stuck, because every thread waits:
  the first thread in `std.sys.wait`, .. called by `std.sync.Mutex.lock[u32]`, called by `crosswise.both`
  thread 1 in `std.sys.wait`, .. called by `std.sync.Mutex.lock[u32]`, called by `crosswise.both.closure0`, ..
```

`opc test --order 24 FILE` runs only that order, as often as you like, and `--orders 1000` tries more of them. So write a
small test for whatever threads share. With `--native` or `--release`, the system decides about the order, and nothing is
looked for.
