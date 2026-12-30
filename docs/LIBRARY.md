# The standard library: plan and state

What exists for programs is in [GUIDE.md](GUIDE.md), section 5, and in `stdlib/`. This file says what the library is
to have, where each part lives, in which order it is made, and why. Decisions have numbers in
[TECHNICAL_DECISIONS.md](TECHNICAL_DECISIONS.md).

## 1. Rules for every part

1. **One way for each job, under the name that agents know.** Where Rust's library has the same thing with the same
   meaning, it has the same name here (`HashMap`, `push`, `sort_by_key`). Where the meaning differs, the name does too
   (TD-121).
2. **The same input gives the same output, on every machine.** Iteration has a defined order, functions such as `sin`
   are calculated by the library's own code, and nothing depends on a locale, a time zone or an environment variable
   that was not asked for (TD-122).
3. **The signature says everything.** What allocates has the effect `alloc`, what waits `block`, what touches the
   world `io`. There are no hidden threads, no caches in statics and no code before `main` (ARCHITECTURE.md, §9).
4. **Failures are values.** A module has one error type, an enum that implements `Format` and says what happened to
   what. A function traps only if its caller broke a promise, such as an index inside the bounds, and then there is a
   second function that gives an `Option` or fails.
5. **Written in Opoka.** What needs the system goes through a few functions of the C library, all in one place, so
   that the rest runs in the interpreter and on machines without a system.
6. **`unsafe` stays in `core`, `alloc` and `std`.** Packages have none, unless a measurement shows what it is worth.
7. **Compared with something else.** Each part is tested against another implementation on random inputs (Rust's
   library, Python, zlib, OpenSSL) or against the vectors of its standard. A test that only repeats what the code does
   is not evidence.

## 2. Layers

| Layer | Needs | Holds |
|---|---|---|
| `core` | nothing | types, traits, numbers, text as views, iteration, formatting, atomics, locks that spin, functions of mathematics |
| `alloc` | an allocator | `Box`, `Vec`, `String`, arenas, maps, sets, queues, `Rc`, `Arc` |
| `std` | an operating system with a C library | input and output, files, arguments, time, threads, locks and channels that wait, an executor for tasks, sockets, the log |
| packages | what they name | `json`, `parse`, `crypto`, `compress`, `unicode`: nothing in the language or in another layer needs them |

A program for a machine without a system has `core`, and `alloc` once it says where memory comes from. A package says
in its `opoka.toml` which layers it needs; all planned ones need `core` and `alloc` only, so they work without a system.
These packages come with the compiler, and are read only if a program names them. `docs/TOOLS.md` says how to use others.

## 3. The directive's list

`+` is there, `·` is planned, in the order of §5.

| Topic | Where | What |
|---|---|---|
| Mathematics | `core.num`, `core.math`, `core.whole`, `core.random`, `core.simd` | `+` vectors (TD-187); `min max abs pow sqrt floor`, `Number` and `Integer` for generic functions; `exp ln sin tan atan2 cbrt` and others; `gcd isqrt ilog2`, wide products; generators with a seed |
| | `big` | `·` whole numbers of any size |
| Collections | `core`, `alloc` | `+` `Span Vec Box Option VecDeque Rc Arc Weak RefCell`, `HashMap HashSet BTreeMap BTreeSet BinaryHeap`; lists of views (TD-124); sorting, and about 50 methods of iterators |
| Strings | `core.str`, `alloc.string` | `+` views, f-strings, search and `split` with a text, a character or a function, `lines join replace repeat`, reading numbers with `text.parse()` |
| Unicode | `core.str`, `unicode` | `+` UTF-8, ASCII classes; Unicode 17: classes, upper and lower case, characters as people see them, normal forms |
| Serialization | `alloc.codec`, `json`, `alloc.encoding` | `+` `Encode` and `Decode` with `@derive`, for any format; `json`; hexadecimal digits and Base64; `·` a compact binary format |
| Parsing | `core.str`, `parse` | `+` a scanner that knows line and column and whose errors show the place; command lines; tables (CSV) |
| Cryptography | `crypto` | `+` SHA-2, SHA-3, HMAC, HKDF, PBKDF2, ChaCha20-Poly1305, AES-GCM, X25519, Ed25519; no branch and no address depends on a secret (TD-146) |
| Compression | `compress` | `+` DEFLATE in both directions, gzip, zlib; `·` LZ4 |
| Hashing | `core.hash`, `core.checksum` | `+` `Hash` and `Hasher`; CRC-32, Adler-32 |
| Networking | `core.net`, `std.net`, `std.io` | `+` addresses as values; `Read` and `Write`, which files and connections share; TCP and UDP |
| Files | `alloc.path`, `std.fs`, `std.env` | `+` paths as text; read, write, list, remove; arguments and variables; `·` a file system in memory for tests |
| Concurrency | `std.thread`, `core.task`, `std.task` | `+` threads and tasks with a scope (TD-125, TD-126), channels and locks for tasks; `·` an executor with several threads |
| Synchronization | `core.sync`, `std.sync`, `core.spin` | `+` `Atomic Mutex RwLock Condvar OnceLock Barrier` and channels; a lock that spins for machines without a system |
| Memory allocation | `core.alloc`, `alloc.allocators` | `+` `Allocator Global Arena`; `Pool` for blocks of one size, `Fixed` for a part of an array, `Counting` for tests |
| Atomic operations | `core.sync`, `core.atomic` | `+` all of chapter 08 |
| Time | `core.time`, `std.time`, `core.date` | `+` `Duration`, clocks; dates by the calendar in ISO 8601, in UTC |
| Error handling | `core.result`, `core.option` | `+` `fails`, `Result`, `Option` (TD-150) |
| Logging | `std.log` | `+` levels and fields, to a function that the program chooses |
| Testing | `opc test`, `std.test` | `+` `@test`; a failed `assert` shows both values (TD-147); random inputs that shrink to the smallest failure (TD-148) |
| Measuring | `opc bench`, `std.bench` | `+` `@bench`; medians with their certainty, comparison with an earlier run (TD-162) |
| Debugging | `opc run`, `alloc.encoding` | `+` the calls that led to a trap, in the interpreter; `dump` lists bytes |

`opc guide library` lists the modules, and `opc guide PATH` shows what one has.

Not planned, because they are systems of their own: TLS, HTTP, databases, time zones, graphics. The directive excludes
drivers and everything else that belongs to one operating system.

## 4. How the hard parts are done

- **Lists of views (TD-124).** `Vec[str]`, `Vec[&Item]`, `Option[&str]` and `HashMap[str, u32]` hold borrows. The rules of
  chapter 05 say what such a list depends on. A view that is copied out of a list does not depend on the list.
- **Hash maps keep the order of insertion (TD-123).** The entries are in one array, and the table holds positions. So
  the order never depends on the hash, and `std` may choose a random key for each process against inputs made to collide.
- **Threads (TD-125).** A `thread.Scope` is the usual way, and lends to threads what is around it. It is a linear value,
  so no program can forget to wait for them. Below the locks and channels are two functions, *wait at an address* and
  *wake*, in `std.sys`, with all else that depends on the system. The interpreter knows them too, and tries many orders
  (TD-127).
- **Tasks (TD-126).** A function with `suspend` becomes a state machine in a frame whose size is known when the program is
  compiled. Nothing is allocated by the language. `core.task` has what an executor is made of, and `std.task` one for a
  thread. A waker is the same for all of them, so code that waits does not depend on the executor.
- **Floats.** Published algorithms with a proof of their error, within one unit in the last place. The tests compare
  with results that were calculated with more digits.
- **Serialization.** A value describes itself to an `Encoder`, and a `Decoder` describes the input to the type, as in
  Rust's serde. Each derive writes both, so a format is written once and a type once.
- **Unicode tables** are made by a tool in the repository from the data files of one version, which the module names.

## 5. Order of work

Done first, because a mistake would make programs unsafe:

1. the ownership of lists of views;
2. threads, locks and channels;
3. tasks.

Done after that (2026-12-25), each with its tests and its part of the guide:

1. **What agents looked for and did not find** (third check by hand): `HashMap` and `HashSet`, sorting by a key,
   `collect`, `sum`, a `Vec` of `n` equal values, a `Vec` from an array, and `for x in [a, b]`. Modules that are read only
   when a program reaches them, because reading the library is most of the time that a small program takes (TD-136).
2. **Text**: parsing of numbers, `lines`, `split` at text, `join`, `replace`.
3. **The world**: files, paths, arguments, time (TD-137).

4. **The other collections**, `Weak` for `Rc` and `Arc`, channels and a lock for tasks (TD-138).
5. **Mathematics** and random numbers (TD-140).
6. **`Encode` and `Decode`**, `json` (TD-142), `parse`.
7. **Unicode**, hashes, `compress`, `crypto` (TD-146).
8. **Sockets, the log, dates, allocators, helpers for tests and for debugging** (TD-147 to TD-149).

What has a `·` in §3 waits until a program needs it (TD-150).

### Compared with

| What | With | Inputs | Different |
|---|---|---|---|
| iterators, lists, text, numbers from text, paths | Rust's library | 180,000 | 0 |
| `BTreeMap` | a sorted list | 60,000 steps | 0 |
| functions of mathematics | mpmath, 200 digits | 184,000 | at most 0.82 units in the last place |
| `json` | Python | 180,000 documents | 0 |
| `compress` | zlib | 27,000, a third of them damaged | 0, after one correction |
| `crypto` | hashlib and OpenSSL | 21,000 | 0 |
| `unicode` | Rust, `regex`, `unicodedata2` | 235,085 | 0 |
| tables, Base64, dates, addresses | Python | 100,000 | 0 |

`tests/freestanding/library.op` uses maps, JSON, gzip, SHA-2, Unicode, mathematics, dates and the scanner on x86-64 and ARM machines without
an operating system, in QEMU.

The tools are in `tests/tools`: `library.py`, `mathematics.py`, `formats.py`, `compression.py`, `encryption.py`, `characters.py`, `texts.py`.

After that comes the comparison that was agreed with the maintainer: the same programs in Opoka and in Rust, written by the
same agents.
