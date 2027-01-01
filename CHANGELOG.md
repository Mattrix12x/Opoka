# Changelog

## 2027-01-01: Text, solid things and sounds

- **The package `web/flat`** draws text from TrueType fonts, boxes, lines and pictures over what `web/page` shows, in a browser and in a window.
- **The package `web/solid`** lets balls and blocks fall, bounce, slide, stack and come to rest, also on uneven ground, and has places, turns and matrices for three dimensions. The same steps give the same numbers, bit for bit, on x86-64 and ARM, on Linux and in Wine, with LLVM, with Cranelift and in the interpreter.
- `web/heap` shows both together, with shadows.
- **The package `web/tone`** calculates sounds and music: instruments, filters, echoes and rooms, what wood, metal, glass and others sound like when they are hit, wind and several kinds of rain for loops, and melodies from lines of text. `web/tones` is a board to listen to all of it.
- Mended: `x.clamp(0.0, 1.0)`, `signum`, `rem_euclid` and `div_euclid`, which whole numbers have too, were unknown for `f32` and `f64`, if nothing else in the program came from `core.math`.

## 2026-12-31: Programs for Windows

Decision: TD-194.

- **`--target x86_64-windows`** makes programs for Windows, on Linux too, that need no C library and nothing of Microsoft's: `.exe`, `.dll` and `.lib` (`docs/TARGETS.md`, §10). What `std` asks a system for is written in Opoka there. `--window` is for programs without a console: a box shows why one has ended.
- **Programs that use `web/page` get a window**: `web/make.py --windows` makes one `.exe`, with OpenGL, sound, keys, mouse and gamepads, all of it in Opoka (`web/page_windows`).
- `page` has more: `input.typed()` for what somebody writes, with the characters of their keyboard, and what they paste; `input.was_repeated` for keys that are held; `page.fill_screen`, `page.close` and `page.HAS_WINDOW`.
- `Volatile.new` makes a cell that something else than the program changes.
- Not there: `std.net`. Everything was tested in Wine 9; on Windows 11 itself, `web/waves` runs smoothly, and nothing else was tried yet.

## 2026-12-31: Programs run in browsers

Decisions: TD-192, TD-193.

- **`--target wasm64-none`** makes WebAssembly with 64-bit addresses. `opc build --shared` makes a module that a page loads: the page calls what it exports and gives it the functions that it asks for. It runs in Chrome, Edge and Firefox (`docs/TARGETS.md`, §9).
- All tests of the language pass there, as they are and optimised, and values travel to and from C by the rules of Clang.
- **The package `web/page`** gives such programs pictures through WebGL 2, sound, keys, the mouse, gamepads, kept data and a heap, without `unsafe` code of their own. `web/make.py` makes one HTML file of a program. `web/waves` shows it.
- **Opoka inside of a program**: `opc.live` of the compiler in Opoka checks a text and runs its functions, also in a page (`docs/TARGETS.md`, §9).
- Mended: the interpreter of LIR takes calls of C functions with more parameters than they name; thousands of lexical errors on one line no longer take minutes.
- `@cfg(arch("wasm64"))` replaces `wasm32`, which the compiler never had.

## 2026-12-28: The aliasing rules, and a kernel

Decision: TD-188.

- **The interpreter checks the aliasing rules** of unsafe code (UNS-6), which are now written precisely: two borrows for the same memory of which one is exclusive, memory that changes behind a shared borrow, and use of a borrow after somebody
  else has used the memory. The message has both places (`tests/undefined/aliases.op`; what is allowed is in `tests/run/aliases.op`).
- **A kernel** is being written in Opoka, as a project of its own. It starts in QEMU, writes to the screen, and reports exceptions. Its first hour found the mistakes below.
- Mended:
  - a `static &mut T` was moved into a function that takes `&mut T`, and not lent (MEM-15);
  - the compiler crashed on `in(sym) f` in assembly if `f` had a syntax error;
  - a syntax error in one module led to "please report it" in another one.
- For the kernel's memory:
  - constants count as literals for effects, so `x % PAGE` cannot trap (EFF-5, TD-190);
  - `asm` has the option `noio`, for instructions that are not `pure` and communicate with nobody (HW-3, TD-189);
  - the linker script names the parts of a program: `__stack_bottom`, `__text_start`, `__rodata_start`, `__data_start`;
  - `opc fix` adds the trait that a derived one needs: `@derive(Eq)` becomes `@derive(PartialEq, Eq)`.
  - the linter no longer calls the effect `block` superfluous in a function with assembly.
- For the kernel's threads:
  - **the optimiser removed writes that were needed**, and read old values: if a function that can fail gives a pointer or a borrow, or a pointer is one of several results, the optimiser did not
    know that others can reach the same memory (`tests/run/failing_pointers.op`). It happened with `--release` only, and never with memory from `malloc`. A stress test of the kernel's threads found it;
  - `run[F]` can be used as a value: written type arguments count there too (TYP-47, `tests/run/function_values.op`);
  - TYP-48 says what `(x.m)(args)` means if `x` has a field and a method with that name;
  - the number of an array can be a constant of another module: `[0; turns.SLOTS]`;
  - the linter does not ask why nothing reads the parameters of a `@naked` function.
- For the kernel's programs:
  - a method or a field that is private to another module no longer hides one behind it: `p.leave()` of the value in an `Arc` was refused, because `Arc` has a private `leave` (TYP-48, `tests/run/private_names.op`);
  - `Span.get_range` and `SpanMut.get_range_mut` give a part, or `none` where `v[a..b]` would trap (`tests/run/parts.op`).
- **Two ways to break memory without `unsafe` are closed.** Both came from special names that nobody had tried from ordinary code:
  - a destructor could be called by hand: `Drop.drop(&mut b)` of a `Box` freed its memory twice (MEM-7);
  - a program could declare the compiler's own operations with `extern "intrinsic"`, such as a view of any length on any address (FFI-1).
- **Nonsense that was accepted without a word**, found by accident in the kernel and then by looking for more of the kind. All of these are errors now:
  - two fields, two variants or two type parameters with one name (MOD-7). `S(a: 1, a: 2)` even ran;
  - `@derive(Debug)` and every other name that cannot be derived, or one that is there twice (TYP-39);
  - layouts that do not exist, such as `@layout(packd)` (ATT-2), and `@discriminant` in an enum without a layout (MEM-34);
  - `extern "C"` and every other word but `"c"` (FFI-1). Opoka's own compiler had one;
  - `@cfg(os("linus"))` and `@cfg(arch("x86"))`, whose code was silently left out (CMP-7);
  - `u8[u8]` and `T[u8]` (TYP-47), `@deprecated(word)` (ATT-12), and `fn main[T]()` (MOD-17);
  - `{x:?}` had an error without a rule, and only where a program used it (TYP-24).
- `f(Option.none)` for a function with a type parameter said "please report it"; now it says what is not known (TYP-47).
- `"".repeat(n)` counted to `n`.
- A field of a struct that is no `ref struct` is reported once and not twice if it is `pub`.
- Better messages: `screen.clear()` without an import gets `use kernel.screen;` as a fix if the program has such a module, and a wrong `use` is reported once.

## 2026-12-28: Phase 14, how mature Opoka is

The review is [docs/MATURITY.md](docs/MATURITY.md). Decisions: TD-185 to TD-187.

- **Every rule has evidence**: a test names it, or `specification/evidence.txt` says which test shows it. The specification's tool checks that. New tests follow the text of the rules (`tests/run/rules_types.op`,
  `rules_effects.op`, `tests/hosted/rules_threads.op`).
- **The interpreter notices much more undefined behaviour** (UNS-10): memory that nobody has written, wrong values of `bool` and `char`, wrong alignment, pointers that leave their variable, borrows and views of
  what is not there (`tests/undefined`).
- **Vectors**: `core.simd` has `Simd[T, N]` and `Mask[N]`, with operators (TYP-25). A dot product takes a sixth of the time of the loop.
- **Advice leads somewhere** (TD-186): nine kinds of fixes that went in circles or broke the program are mended, and `opc fix` tries fixes one by one if they do not work together.
- `core.mem.type_name[T]()`; `opc check` says what each hole expects; a list of the compiler's dependencies with their reasons.
- Better messages: `[u8; N * 2]` gets its braces, `size_of[&dyn A]()` says how to name the type, `fails &u32` says what can stand there, `Box[dyn Fn(..)]` says how to keep a closure, and `iter.u32` that `core.iter` has no such item.
- Now errors, as the rules said: a bound that is less visible than its function (MOD-13), and an effect that is listed twice (EFF-3).
- Mended:
  - `v[next()] += x` found its place twice if the type of the number was a type parameter;
  - in `c ? 1 : trap("x")`, the number did not get the type that was expected;
  - a fix for a variable in a pattern such as `Port(state: state)` changed the name of the field;
  - a fix for a destructor with `effects [trap]` wrote a second clause.

## 2026-12-27: Phase 13, the compiler in Opoka compiles itself

Decisions: TD-183 and TD-184.

- **`selfhost/` is a compiler for Opoka, written in Opoka**: 78,000 lines, which `compiler/port` writes from the sources in Rust. It checks programs, and writes MIR, LIR and LLVM's text, optimised or not, for x86-64 and ARM.
- **It compiles itself.** Stages 1, 2 and 3 are equal bit for bit, and what it writes is what the compiler in Rust writes, byte for byte, messages included.
- **`static` is much less work** (TYP-29, SYN-37): `Vec[static str]` can be a `Vec[str]`, iterators over static data give `static` elements, closures need not say the word, and plain texts find `static` keys in maps and sets.
- **Closures can be handed on** (MEM-24): `list.iter().map(fn [&mut f] (x: &T) -> U { return f(*x); })` is right for an `f: &mut F`.
- New in the library: `Clone` for `Cell` and `alloc.vec.IntoIter`, the comparisons and `Hash` for `BTreeMap` and `BTreeSet`, lists of characters as patterns (`text.split(['(', ')'])`), and views and shared values as keys (`Span[T]` for `Vec[T]`, `&T` for `Rc[T]`).
- Mistakes that the translated compiler showed, all mended and with tests:
  - an empty list inside of `static` data got an address that was not aligned, in native programs;
  - `static &mut T` could be copied, which gave two writers at once;
  - a bound such as `F: Fn(..)` in an `impl` was not checked, and the compiler stopped later with "wrong graph";
  - a call that never returns, where a value is wanted, made LIR that is not valid;
  - a function that is given on could make the ownership checker refuse correct programs.

## 2026-12-27: Round 5 with four agents, and what it changed

Record: `docs/research/experiments/manual-checks/README.md`; decision: TD-182.

- **`x is pattern`** asks whether a value matches: `t is Token.name(_)`, `c is 'a'..='z' | '0'..='9'`. `is` is a keyword now, except behind `.` and `fn`.
- **A `match` can be the arm of another one**: `0 => match b { .. },`.
- **`opc fix`** writes `is` for `matches!` and for `x is not P`, completes the effects of a closure, and lets a function take closures with the effects that it has itself.
- Four agents wrote the same six programs in Opoka and in Rust. For the three that were also in round 4, right after `opc fix`: 7 of 18 in Opoka and 8 of 18 in Rust. In round 4, with other tasks, it was 4 and 14.

## 2026-12-27: A hunt for mistakes before phase 13

Decisions: TD-179 to TD-181.

- **A hole in the ownership rules is closed (MEM-10)**: an exclusive borrow in a struct could be passed on to a function through a shared borrow of that struct, which gave two writers at once. The ownership checker looks for this by itself now, too.
- **`f(w.n, w)` is right**: a number can be read out of what a later argument lends.
- `let r: &mut S = s;` lends `s` and no longer takes it away. Assignments, fields, `for` over a view and `return` lend as well.
- **The compiler needs about 30 % less time** for everything, with another allocator and another hash (TD-180).
- **`opc fix` repairs most habits of Rust** (TD-181): macros, `while let`, texts added with `+`, patterns with `&`, names of another form, effects of own traits, and more.
- New in the library: `core.mem.take`, `Option.unwrap_or_default`, `or_default` for values that borrow, `&str` as a key of maps with `String`, `join` and `collect` for `&String` and `&char`.
- `tests/tools/short.py` compares every very short function out of a set with Rust, and `tests/tools/circles.py` compares random programs whose functions call each other in circles.

## 2026-12-27: Three improvements before phase 13

Decisions: TD-177 and TD-178. More evidence for TD-176.

- **Faster rebuilds**: what the optimiser has made of each function is kept between builds. After a small change in 32,000 lines, `--release` takes 2.6 s instead of 5.4.
  `OPC_RECHECK=1` does the work anyway and compares.
- **An endless build is gone**: with `--release`, a small function that calls itself several times could be copied into its callers without an end.
- **Hints for missing imports** know every public name of the library: `BufWriter`, `Stdin` and other well-known types get their import as a certain fix, functions and types with common names
  as a proposal, and `Hashmap` or `BufWritter` are corrected and imported at once.
- `io.println(n > 1 ? "many" : "one")` is right (TD-178). A mistake in the declaration of an enum no longer makes every pattern with it a mistake.
- `Box.leak`, which the specification promised, is there.
- The rules for `static` values are tested with all functions of up to three statements out of 63, besides the older set.

## 2026-12-27: Phase 12, performance compared with C, C++, Rust and Zig

Reference: `docs/PERFORMANCE.md`; decisions: TD-172 to TD-176.

- `benchmarks/compare.py` measures programs and compilers in five languages: speed, memory, size, start, instructions, and compiling from nothing, on one processor, after
  a change and without one. The kernels exist in all five, with four programs that use the libraries, and a generator of large programs.
- **The library is faster**: writing numbers and lines 3 to 5 times, words in a hash map 2.6 times, sorting 2 times (what stands in the opposite order 25 times). Lists grow with half of the memory.
- **The compiler is faster** with large programs: 1,000 functions with `--release` take 4.8 s, and took 72. It uses all processors, and a build in which nothing changed takes 0.2 s.
- **Closed a hole**: something that ends soon could be stored behind a `static` value (MEM-24). A method called directly on such a value no longer crashes the compiler.
- `io.stdout()`, `io.stdin()`; `write` for `Vec[u8]`; `Allocator.reallocate`; `Items.take_span`.
- `opc build --times`.

## 2026-12-26: Phase 11, testing and verification

Reference: `docs/TESTING.md`; decisions: TD-167 to TD-171.

- **What was wrong.** A name that nothing declares, at the start of a path, such as a misspelled `itmes.len()`, or `io.println` without `use std.io;`, passed without a word inside of
  closures and beside other errors. It is an error now, with the import as a certain fix if only one module can be meant.
- `Vec[u8, u8]`, a type where a number belongs, a parameter of an `impl` that nothing determines, and anything at all for an effect parameter were accepted. They are errors
  (TYP-34, TYP-36, TYP-47, EFF-8). `@derive(Default)` on an enum without payloads is one, too (TYP-39).
- A type can implement a generic trait more than once, and the arguments of a call choose. Before, the first implementation was taken. Impls with parameters for numbers and
  effects are found.
- The count of a shift, and what is lent as `&dyn Tr`, have types of their own when they are calls or choices.
- A function that calls itself with a larger type each time is refused; the compiler ran for ever before (TYP-36). Three crashes on wrong programs are gone.
- A trait can have a method that takes an object of the same trait; the compiler ended with a full stack before. The same is true of types that contain themselves, of names of types and
  constants that lead back to themselves, which get their messages now (TYP-1, TYP-2, CMP-2), and of a trait that is its own supertrait, which is an error (TYP-33).
- Calls inside of each other with type arguments are checked in a time that grows with their number, and does not double with each level.
- A type that is declared twice gets one message.
- `fn match()` says that the word is reserved. A path into a module that has no such item says so in types as in expressions. A constant that holds borrows gets a fix that works. An
  unknown command of `opc` is named, and one that is called in a wrong way shows how it is used.
- **New tests:** a fuzzer that changes programs as trees (`compiler/fuzz`), whole programs at random in Opoka and Rust (`tests/tools/programs.py`), every short function against the
  ownership rules, tests that want every feature and every code in a test, one for each command, and a tool for coverage (`tests/tools/coverage.py`).
- **Proofs:** the rules by which the optimiser removes checks hold for all numbers (`tests/proofs/ranges.py`).

## 2026-12-25: Phase 10, the toolchain

Reference: `docs/TOOLS.md`, also as `opc guide tools`; decisions: TD-159 to TD-166.

- **Packages**: `opoka.toml`, `opoka.lock`, versions by minimal selection, sources from directories and Git repositories, features, embedded files, promises
  about effects and unsafe code. `opc new`, `add`, `remove`, `update`, `fetch`, `tree`, `audit`. In a package, no command needs a file.
- **`opc lint`**: 19 remarks, with fixes, levels in the manifest and `@allow(lint, "reason")` (ATT-17). It found 11 effect clauses in the library that asked for too much,
  and unused variables and imports there; all are corrected.
- **`opc test`**: `--only`, `--list`, `--json`, `--jobs`, `--timeout`; what a test writes is shown if it fails.
- **`opc bench`**, `@bench` (ATT-18) and `std.bench`.
- **`opc doc`**: pages, JSON, text; `opc doc --test` runs the examples in comments.
- **`opc lsp`**: problems, fixes, hover, definitions, references, renaming, symbols, form, completion.
- Problems have a `category` and a `file`; `--explain` adds the rule and the context (PRO-24); `--sarif`. The protocol has the method `lint` (PRO-23).
- **`--debug`**: debuggers show variables with their types.
- `core.hint.keep`. The fix for missing effects lists all of them at once, `f".."` becomes `String.format(f"..")` where a `String` is expected.

## 2026-12-25: What the fourth check by hand changed

References: `docs/research/experiments/manual-checks/README.md`, round 4; decisions: TD-152 to TD-158.

- `label`, `never`, `todo`, `effects`, `fails`, `safety`, `requires`, `ensures`, `internal` and `linear` can be names. Messages say when a word is reserved.
- Short forms: `x => n = y,`, no comma behind the last arm, one behind a block, `catch e => { .. }`, `x as u64` for `u64.from(x)`.
- The count of a shift can be of any integer type.
- `io.println(x)` takes everything that has `Format`. `&&T` and `&&Box[T]` can stand where `&T` is expected.
- Closures need no dependence clause.
- `Box` has `Clone`, `PartialEq`, `Eq`, `PartialOrd`, `Ord`, `Hash`, `Format` and `Default` if its value has them, so trees made of boxes can derive them.
  `Ordering.then` and `then_with`.
- More certain fixes: hidden variables, captures, `@derive`, bounds, `.clone()`, fields by position.

## 2026-12-25: Phase 9, third part (the rest of the library)

References: `docs/LIBRARY.md`, with a table of what was compared; decisions: TD-138 to TD-150. Every module below describes itself:
`opc guide library`, `opc guide core.date`.

- Collections: `BTreeMap`, `BTreeSet`, `BinaryHeap`, `RefCell`, `Weak`, a complete `VecDeque`; channels and locks for tasks; `core.spin`.
- `core.math`, `core.whole`, `core.random`, `core.date`, `core.net`, `core.checksum`; `alloc.codec`, `alloc.encoding`, `alloc.allocators`;
  `std.net`, `std.log`, `std.test`, `std.random`; `Read`, `Write`, `BufReader`, `BufWriter`.
- Comparing with zlib on more inputs at the end showed that `compress.deflate` accepted damaged data whose codes have gaps. It refuses them now.
- Packages `json`, `parse`, `compress`, `crypto`, `unicode`.
- In the interpreter, an `assert` that fails shows both values, and a trap shows the calls that led to it.
- `opc guide MODULE` prints what a module has. `@encoded` names fields and variants in formats (ATT-16).
- The language: f-strings take any expression without braces, closures can capture `self`, `bool` has an order, a static may own,
  `a[i..j]` of an array is a view, ranges can be of any type.
- An empty program is checked in 5 ms instead of 43, because the sockets and formats have modules of their own.
- `x orelse { .. }`: a block may stand after `orelse`, as after `catch` (TD-151).
- Hints name the literal that needs a type in more loops, and the trait that has to be imported for `T.function(..)`.

## 2026-12-25: Phase 9, second part (maps, iterators, text, files)

References: `docs/LIBRARY.md`, `docs/GUIDE.md` §5; decisions: TD-129 to TD-137.

- `tests/tools/library.py` compares the library with Rust's on random inputs. Corrected by it: `lines` keeps a last `\r` that
  no `\n` follows, and a path that ends in `/.` has the same name and parent as without it.
- `alloc.map` with `HashMap` and `HashSet`, which keep the order of insertion, and `entry(k).or_insert(0)`.
- Iterators: about 30 new methods, among them `collect`, `sum`, `zip`, `chain`, `rev`, `peekable`, `flat_map` and `max_by_key`. Ranges are iterators.
  Closures in them may have effects, such as `alloc` (EFF-21).
- `Vec`: `from`, `filled`, `extend` with anything that has elements, `append`, `retain`, `dedup`, `drain`, `split_off`, `resize`. `sort`, `sort_by` and `sort_by_key`
  keep the order of equal elements. Views: `chunks`, `windows`, `binary_search`, `rotate_left`, `reverse` and others.
- Texts: `find`, `split`, `replace` and others take a text, a character or a function; `lines`, `split_whitespace`, `split_once`, `strip_prefix`, `parse`,
  `join`, `repeat`. Floats are read exactly.
- `std.fs`, `std.env`, `std.time`, `std.process`, `alloc.path`; `io.read_line`. `opc run FILE -- WORD...` gives a program arguments. The interpreter has all of that too,
  also on Windows; through the protocol, programs get no files.
- Language: `v.iter()` and `v.sort()` on what owns the values (TD-129); `for x in &v`, `&mut v` and `[a, b]`; bounds `I.Item: Ord` and `I.Item = u32` (TYP-53); `T: Number` with
  operators (TYP-54); type names in effect lists (EFF-21); `@discardable` (ATT-15); implementations that only their bounds tell apart (TYP-35);
  a default of a type parameter may name the ones before it; `internal` fields; `union` and `var` as names of methods.
- `static T` is `T` where nothing is borrowed. A result that borrows from its only borrowed parameter gets the clause by a certain fix.
- Changed: `core.num.parse_u64` and `parse_i64` are gone, `text.parse()` does that; `io.Error` is a struct with a kind and a path; `HashMap.remove` keeps the order (TD-123).
- Only the modules of the library that a program can reach are read (TD-136).

## 2026-12-24: Phase 9, first part (lists of views, threads, tasks)

References: `docs/LIBRARY.md`, `docs/THREADS.md`, chapter 08; decisions: TD-121 to TD-128.

- `Vec`, `Box`, `Option` and other generic types can hold borrows, such as `Vec[str]`. The ownership check tells apart each place in a
  type that borrows (TD-124). Eight kinds of programs that read memory after its end were accepted before.
- Threads: `std.thread` with `Scope`, whose threads may borrow, and `spawn`; `std.sync` with `Mutex`, `RwLock`, `Condvar`, `OnceLock`,
  `Barrier` and `channel`; `alloc.arc.Arc` (TD-125).
- The interpreter runs threads. `opc test` tries 64 orders of each test that starts some, and reports data races, orderings that are too
  weak and threads that wait for ever; `--order N` and `--orders N` (TD-127). The protocol has them too (PRO-22).
- Tasks: functions with `suspend` really pause now, as state machines in a frame of known size (CON-25, TD-126). `std.task` has an executor
  for one thread, with `run`, `Scope`, `sleep`, `yield_now` and `blocking`; `core.task` has what executors are made of.
- A lock cannot be held where a task can pause (CON-26, `@must_not_suspend`, TD-128).
- `alloc.rc.Rc`, `alloc.deque.VecDeque`, `core.time.Duration`, `core.cell.Interior` for types that borrow; `for x in v` takes the elements out
  of a `Vec` (`IntoIterator`).
- `opc guide threads`, tested like the other guides.
- `let _ = x;` ends the value of `x` at once. A `Vec` destroys its elements from the first to the last, as Rust does and MEM-7 says for arrays.
- `Send` and `Sync` of closures depend on what they capture, and those of views and cells on what is in them. Exclusive borrows that are
  receivers by value are lent like arguments. What a thread waits for is no effect of whoever starts it.
- Certain fixes: imports with the paths of Rust, such as `std.collections.VecDeque`; fields and arguments in another order; `none` in a
  pattern. Hints for `drop(x)`, `min(a, b)`, `len(x)`, `a == not b`, and for a value that has to be consumed with `await`. An import of
  something that a module does not have lists what it has.
- Texts in an array, `["a", "b"]`, are `str` and not `static str`, unless that is asked for.
- Fixed: a call that uses a closure up ended its captures only with the caller. A mistake in a pattern gave a second message about a name
  without a place.

## 2026-12-24: After the third check by hand

Reference: `docs/research/experiments/manual-checks/README.md`; decisions: TD-119, TD-120.

- `x => return y,` as an arm, `f"{*x}"`, `io.println("text")`, and a `&Box[T]` for a `&T` are right.
- `io.read_text()`, `String.as_bytes()`.
- Certain fixes for `*boxed`, for `.span()` of a `Span`, for patterns that leave out the names of fields, and for the missing effects of private
  functions. `opc fix` no longer stops when the same mistake is in two functions.
- One message instead of many for a `Vec` of borrows, and advice for a closure that is given to a `&mut fn(..)`.

## 2026-12-24: Phase 8 (foreign function interface)

Reference: `docs/FFI.md`; decisions: TD-107 to TD-118.

- Structs, unions, packed structs, enums with and without payloads, and numbers of 128 bits travel by value to and from C, by the rules
  of System V on x86-64 and of the AAPCS64 on ARM (FFI-2, TD-107). `tests/tools/abi.py` compares random types and signatures with GCC
  and Clang.
- Arrays can be fields of types for C, and unions can derive `Copy` and `Clone` (TYP-39, TD-108).
- Variadic functions of C can be declared, `fn printf(format: Ptr[u8], ...) effects [io] -> c.Int;`, and called (FFI-7, TD-109).
- Strings for C: the literal `c"text"` (LEX-22), `core.c.CStr` and `alloc.c.CString` (FFI-9, TD-110). `core.c` has the names of C's types
  of numbers: `Int`, `Long`, `Char` and others.
- A foreign function can be a value of the type `extern "c" fn(..)`, for example a callback for another one (FFI-4).
- Certain fixes: a literal, a borrow or a small number where C takes a pointer or an `int`; `@cfg(not(..))` and `@cfg(target_os = "linux")`
  as other languages write them; `x[a..]`, which needs an end; `as_ptr`, which is `ptr` here.
- In a `let` and a `for`, a variable can have the name of a variant (SYN-40). Names of types can have words of one letter, such as `CStr`
  (SYN-46). A `ref struct` of static parts is static where that is expected (TYP-29).
- The interpreter says where a program calls a foreign function that it does not have, and that `--native` can.
- `opc bind HEADER` makes declarations of C headers (TD-111). `tests/tools/headers.py` compares them with C, with random headers.
- `-l NAME`, `-L DIR` and shared libraries as files (TD-114).
- Constants and statics can hold raw pointers to statics and literals, null, and addresses that are numbers (CMP-6, TD-112).
- `core.c.function_at` and `core.c.address_of` for functions at addresses (FFI-10, TD-113). `unsafe extern "c" fn` can be defined.
- `core.mem.zeroed`, `PtrMut.write_bytes`, and default values for raw pointers, arrays, `Option` and unions (TYP-39).
- `@layout(packed)` for unions. Fields of packed structs and bit layouts can be compared, printed and matched (TD-115).
- `opc header FILES` writes the header of a library in Opoka for C and C++ (TD-116). `Box.into_raw` and `Box.from_raw` let C keep a value.
- Statics can be exported, for tables and variables that C reads (ATT-6). A function without the rules of C cannot, with a certain fix,
  and the types of exported and foreign statics are checked (FFI-2).
- `opc bind --inline FILE.c` writes C functions for those whose bodies are in a header. The binder compares each layout with Clang's before it
  writes anything.
- Macros that stand for types, or for functions and variables through other macros, become declarations too.
- `PtrMut.to_ref`. Certain fixes for `0` and `Option.none` in place of a null pointer, and for `p.address()`. A value of the wrong type is
  called that, also where its type arguments are not known.
- An interpolation can contain literals, `f"{(name orelse "?")}"` (LEX-17, TD-117).
- `opc guide c` and `opc guide targets`; the method `guide` of the protocol takes a `topic`.
- Programs with zlib, SQLite, OpenSSL, PCRE2, GLib, cairo, Expat, C++, Rust and Python, and code in C and Opoka that LLVM optimises together, are tests now (`tests/ffi`, TD-118).
- Certain fixes for `x => return y,` and for a `,` behind the block of an arm. Hints for `unsafe impl`, `unsafe extern "C" { .. }` and statics
  that are not `Sync`. An error no longer makes others about types that follow from it.
- Fixed: LIR as text confused functions that came after a `weak` one. `@cfg("linux")`, `@cfg(5)` and the pattern `S(_: x)` crashed the
  compiler. Derived implementations for structs with a bit layout were wrong, and patterns through a borrow could borrow a misaligned
  field. Arrays of values that own something could not be cloned. `match` on a field of a bit layout read the wrong bits.

## 2026-12-23: Phase 7 (backends and target architectures)

Reference: `docs/TARGETS.md`; decisions: TD-095 to TD-106.

- `opc` makes code for ARM (AArch64) too, through Cranelift and through LLVM: `--target aarch64-linux`. `opc targets` lists
  all machines. `opc run` and `opc test` use QEMU for the others.
- Programs without an operating system: `x86_64-none` and `aarch64-none`, with a start, a linker script and the functions of
  a C compiler's library written in Opoka (`core.support`). `--at`, `--stack`, `--script`.
- Code for kernels, `x86_64-kernel` and `aarch64-kernel`, which leaves floats and vectors alone. A module in Opoka works in
  Linux 6.8 (`tests/freestanding/linux`).
- Libraries for C: `--shared` and `--archive`. Files that end with `.o`, `.a` and `.s` can be part of what is built.
- `@interrupt`, `@naked`, `@section`, `@entry`, `@trap_handler`, `@global_allocator`, and `in(sym) NAME` in assembly, which has
  one text for each line now.
- Features of processors: `@target_feature`, `core.arch.has_feature`, `--features`, and `--cpu` for both backends.
- Operations on literals are calculated at once and have no effects (TYP-6, EFF-5).
- Certain fixes for `export "c" fn`, `assert a == b;`, methods of `str` on a `String`, and `Span.from_raw_parts`.
- RISC-V and WebAssembly were tried: all 112 tests pass with the patches in `docs/trials`. They are not part of the compiler.

## 2026-12-23: The language learns from agents that see it for the first time

The maintainer gave a second, harder prompt to three agents by hand: the guide and 12 small programs. 26 of the 36 answers were
right at once, 29 after `opc fix`, and 35 after one more message with the errors in them. That is no measurement of E2
(`docs/research/experiments/manual-checks`). Where several agents made the same mistake, the language changed:

- A type parameter of a function for a callable, `F: Fn(..)`, takes closures that borrow without the word `ref`. A callable
  that is kept has the type `static F` (TYP-30, TD-090).
- `&x` and `&mut x` in the list of a closure lend what `x` leads to if it is itself a borrow (SYN-37, TD-091).
- `Box`, `String` and `Vec` need no `use` (MOD-9), and `f(x) catch _ { }` is right if the call has no result (ERR-6, TD-092).
- Byte literals: `b'x'`, `b'\n'`, `b'0'..=b'9'` (LEX-16, TD-093).
- In a pattern, a name in upper case is a constant (SYN-40, TD-094).
- Certain fixes for a literal in the wrong quotes, `b == '('` or `text.split(",")`, for `catch e => { .. }`, for `b'text'` and for
  `'0' <= c <= '9'`. Better messages for conversions that do not exist and for callables that are kept.
- The guide says what the agents had to guess, and lists the methods of numbers and iterators.
- The comparison with Rust's borrow checker also captures borrows now: 52,000 more functions without a difference.

## 2026-12-23: Phase 6 (the optimisation engine) complete

- `opc build --release` optimises programs: ten passes over LIR, with proofs that checks cannot fail, knowledge of
  what memory holds, and allocations that move into the stack frame. Reference: `docs/OPTIMISER.md`; decisions:
  TD-079 to TD-089.
- LLVM is a second backend. It gets LIR as LLVM IR in text and is used for release builds if there is a Clang.
- Rewrite rules are data, and each has a proof for all numbers. `opc rules` proves rules, and `--rules` uses those of
  others if they can be proved.
- Decisions of the optimiser can be written down and given: `--decisions`, `--policy`, and `benchmarks/tune.py`, which
  lets chance or any program propose better ones.
- Profiles: `--profile-to`, `--profile`. Also `--backend`, `--cpu`, `--without` and `emit --llvm`.
- LIR has an interpreter, which runs all test programs and is the reference for the optimiser. A load of LIR says if
  it may read what nothing has written (TD-088).
- Positions in LIR name their file, so that code keeps its place when it is inlined.
- 13 kernels in Opoka and C. With all checks, they take 1.09 times as long as C with the same LLVM (geometric mean),
  1.37 times with Cranelift, and 2.84 times without the optimiser.
- Specification: MEM-28 says that an allocation that nothing uses may be left out.
- Library: `Vec.push` keeps its rare part in a function of its own.
- After the delivery: three agents that had never seen the language wrote or repaired 36 of 36 small programs right at
  once, in a check by hand that does not count as E2. The guide that they got became `docs/GUIDE.md`, `opc guide` and the
  method `guide`. Better messages for a missing `*`, for closures and what they capture, for loops that count for
  indexes, and for averages; `opc fix` no longer makes `sum += v` worse.
- Found while writing the kernels, for later: `var` takes no tuples apart.

## 2026-12-23: Phase 5 (the intermediate representation) complete

- LIR, a representation close to the machine, with facts for an optimiser, a verifier and a text form. Native code
  is made from it alone. MIR has a verifier and a text form too. Reference: `docs/IR.md`; decisions: TD-069 to
  TD-078.
- `opc emit` prints LIR, with `--mir` the graphs, and with `--test-facts` LIR that tests what an optimiser may
  assume. `opc check`, `build` and `run` take `.lir` files.
- The language got all operations of `Atomic` with their orders, `core.atomic` with fences, `Volatile`, inline
  assembly on x86-64, and arrays that repeat a constant of any type, such as `[EMPTY; 4096]` for atomics.
- Specification: CON-15 (`compare_exchange` fails with the value that it found), CON-17, HW-3, UNS-6 and ATT-11
  extended.
- Fixes for type errors have a test for each kind. New: methods that other languages have (`unwrap`, `to_string`,
  `fetch_add`), missing `effects` clauses, `self: &mut Self`, `_ = f()`, and hints for `.red` and for `unsafe` as a
  value.
- Fixed, found by the new tests: `[x; 0]` never destroyed `x`; the library borrowed the content of `Interior` and
  `Volatile` as if it could not change; atomics of `f64` and orders that an operation cannot have were accepted;
  values, statics and vectors of several gigabytes stopped the compiler or got too little memory; one import that
  failed led to a second error on each static that used it.
- After the delivery: the compiler was built and used on Windows for the first time. The listing of a program from
  there showed that LIR stated the declared effects of functions, which can be too few. They are now worked out
  from the code, and a rule of the verifier checks them (LIR-10, TD-078).

## 2026-12-22: Phase 4 (the compiler) complete

- Type checker, effects, failures, holes; ownership analysis; MIR; interpreter; native code through Cranelift;
  linking; debug information; incremental compilation; the library in Opoka (TD-057 to TD-068).
- `opc run`, `test`, `build`, `expand` and `clean`; directories as packages; `run`, `test` and `type_of` in the
  protocol (PRO-20, PRO-21).
- `tests/tools/borrows.py` and `behaviour.py` compare random programs with Rust. They found that `[a, a]` could
  move a value twice, and three kinds of correct code that were refused. All are fixed.
- Trait objects only behind pointers (TYP-41), re-exports no more visible than the item (MOD-14).
- Started: fixes for type errors, applied by `opc fix` when they are certain.

## 2026-12-22: Phase 3 (AI-native representation) complete

- Started 2026-12-20. The maintainer's decisions are recorded: draft licence `MIT OR Apache-2.0`,
  private hosting, E2 and E3 blocked, provisional name (TD-048).
- Chapter 13, program representation (REP-1..19), and the machine-readable node schema
  `representation/kinds.txt` with a generated JSON Schema.
- Cargo workspace `compiler/`: `opoka-tree` (schema-driven OP-Tree), `opoka-syntax` (lexer,
  table-driven LL(1) parser generated from the grammar, TD-049) and `opoka-driver` (`opc`).
- Tree builder, comment attachment and canonical printer (TD-050); `opc fmt`. Tests check the
  REP-19 laws on every example, on layout variants and on generated trees and comments.
- Specification: REP-3 states the comment rules exactly; CAN-1, 3, 5, 6, 8, 9, 10, 11 and 12 are
  made precise (closure hugging, signature breaking, blank lines, comment spacing); EFF-4 keeps
  `effects [trap]` on closures; TYP-30 allows each modifier once. The module and blocks are
  attachable kinds.
- OP-JSON and OP-Bin codecs, BLAKE3 body and interface hashes, DeclPaths, and decoders that
  reject non-canonical trees.
- Nesting limits (REP-20, TD-051): trees at most 256 nodes deep, brackets at most 256 deep. Every
  pass fits in 1 MB of stack at the limit. This fixed a stack overflow in the printer and the tree
  builder; the printer now writes to a flat layout list, and the builder follows the tree.
- LEX-5: a doc comment that documents nothing is an error. Before, a `//!` comment further down a
  file could become module documentation when `use` items were sorted.
- The parser and lexer take linear time on long lines and deep nesting, and comments attach in
  linear time.
- The reference and the Rust parser are compared on randomly damaged programs as well.
- Five example files and three chapter examples rewritten in canonical form: sorted `use` items,
  lines over 100 columns broken, a `safety` clause on its own line.
- Chapter 14, the AI Interaction Protocol (PRO-1..19), with `opc serve` and `opc call`, 18 methods, and
  a conformance suite in `specification/protocol/` (TD-056).
- Edits by address in plain-text envelopes (TD-055). REP-16 to REP-18 now say what was built: addresses
  refer to the program before the batch, all refusals are reported, and empty places can be filled.
- Error recovery at the next statement, member or item (TD-054). Declarations that do not parse have
  addresses, such as `geometry.Square.error.0` (REP-7, REP-8).
- Diagnostics with rule IDs as codes, in three renderings, and fixes that have been tried (TD-052).
  `opc fix` applies those that are certain.
- 37 more foreign habits are recognised, each with an invalid example (chapter 03 §10).
- `opc check` also checks 36 rules that need no types, and finds names that nothing declares.
- E4: 92.0% of the borrows in 27 `no_std` Rust crates could be expressed, below the target of 95%.
  A dependence clause may now name `*p`, what a borrow leads to (SYN-11, MEM-18, MEM-19, TD-053), which
  raises that to 99.2%.
- Fixed in the specification: five examples in chapter 11 used `Ptr` without importing it.

## 2026-12-20: Phase 2 (language specification) complete, as a checked draft

- Specification chapters 06–12: effects (EFF-1..20), errors (ERR-1..15), concurrency
  (CON-1..24), modules (MOD-1..18), compile time and attributes (CMP-1..9, ATT-1..12), unsafe,
  FFI and hardware (UNS-1..11, FFI-1..6, HW-1..5), contracts and holes (CTR-1..9, HOL-1..5).
- 301 rules in all, and 63 executable examples with verdicts, which both parsers parse.
- Decision log: TD-035 to TD-047, with update notes on TD-004, 009, 010, 011, 012, 029, 030
  and 032.
- Started 2026-12-19. Tracking files created.
- Grammar `specification/grammar/opoka.ebnf` (149 rules, LL(1), 0 conflicts) and checker
  `specification/tools/opspec.py` (LL(1) proof, exact expected-token sets, repair hints for
  foreign idioms, `next` prefix command, Lark LALR(1) cross-check, rule-reference check,
  executable examples in chapters).
- Examples: 9 valid programs, 35 invalid programs with expected diagnostics, 2 prefix tests.
- Specification chapters 01–05 (LEX-1..21, SYN-1..46, CAN-1..12, TYP-1..50, MEM-1..38).
- Lexer rejects reserved foreign tokens and invisible or bidirectional controls (LEX-18, LEX-21).

## 2026-12-19: Phase 1 (research) complete

- `docs/RESEARCH.md`, `docs/DESIGN_PHILOSOPHY.md`, `docs/ARCHITECTURE.md`,
  `docs/TECHNICAL_DECISIONS.md` (TD-001 to TD-034).
- Experiment E1: token cost of 14 notations under 4 tokenizers; Rust, C and Zig
  samples compile and pass the same tests.
- Observation O1: Zig does not type-check unreferenced declarations.
