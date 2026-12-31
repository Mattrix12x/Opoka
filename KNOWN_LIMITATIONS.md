# Known limitations

- **Left out of the library** (`docs/LIBRARY.md`, §3): whole numbers of any size, LZ4, a compact binary format, TLS and HTTP.
- **Cryptography** has not been reviewed by anybody else (TD-146). AES-GCM reaches only 23 MB/s, because it does not use the
  instructions that processors have for it. ChaCha20-Poly1305 reaches 210 MB/s.
- **Speed**: `ln`, `exp`, `powf` and `tanh` take two to four times as long as in glibc (TD-140). Compressing is 2.6 times slower than zlib at
  level 6, and decompressing twice.
- **Sockets** (`std.net`) work only as machine code, not in the interpreter.
- **`BufWriter`** has to be told to `flush()`. What is still in it when it ends is lost, because a destructor cannot say that writing failed.
- **Loops**: a loop such as `for i in 0..3` counts with `i64` if nothing says another type. The message says which
  number needs a suffix.
- **Iterators**: `flat_map` needs a function that gives an iterator, not a list (`list.into_iter()` makes one). `take` has no `rev`.
  If `chain` gets elements of another type, the message comes only where the result is used.
- **Files**: paths have to be UTF-8. A `File` has no buffer; use `BufReader` and `BufWriter`. Machine code uses `statx` of Linux.
- **Searching a text** compares at every place, which is slow for texts such as `aaaa..ab` in `aaaa..`.
- **The parts that `split` gives** count as borrowed from the separator too, if that is a borrowed text.
- **Threads** (`std.thread`, `std.sync`) need Linux as machine code. The interpreter runs them for every target. There are no
  names and sizes of stacks for them, and no values that belong to one thread.
- **What the interpreter does not show of threads** (PRO-22): an exchange that fails for no reason, a wait that ends for no
  reason, and orders of writes to different addresses that differ from the order in which it runs them. 64 orders are not
  all orders: a mistake that needs a rare one can stay hidden.
- **What the interpreter does not notice of unsafe code** (UNS-10): a
  `str` that is not UTF-8, and memory that is given back with another layout. Of the aliasing rules (UNS-6), it does not check what is done through
  a pointer that was made of a number or that came out of an atomic, and it hears nothing of what foreign code does.
- **Tasks** (`std.task`): each executor has one thread, and no executor moves tasks between threads (CON-13). Nothing
  waits for files or sockets but `task.blocking`. A function with
  `suspend` cannot be behind a function pointer or a trait object, and a recursion needs a task for each level (CON-25). That a
  generic function awaits itself is only found when code is made of it. The rule about locks (CON-26) does not look at type
  parameters. The interpreter sees a whole frame as one block of memory.
- **`Rc` and `Arc`**: values that own each other in a circle are never destroyed, unless one side is a `Weak`.
- **Atomics** follow the orders that are written. LLVM uses them, and Cranelift makes each one as strong as
  `seq_cst`. They have at most 8 bytes.
- **The compiler in Opoka** (`docs/SELFHOSTING.md`) checks and writes MIR, LIR and LLVM's text. It has no Cranelift, interpreter,
  linter, language server, report of holes, packages with dependencies, or cache between builds, and it needs Clang to make a program. It takes 1.4 to
  1.6 times as long as the one in Rust. Its sources are generated, so changes are made in Rust, and the tool that translates needs the
  sources of Rust's library. It has only been run on Linux.
- **Packages** (`docs/TOOLS.md`) have no workspaces, optional dependencies, features that a dependency turns on, signatures, or
  versions in a subdirectory of a repository. There is no central place for them. Names of packages must be unique in a
  build, so two versions of one package cannot be in it.
- **Lints** follow values only inside of one function, and not into fields or through borrows. What they do not see, they do not
  mention.
- **The language server** checks the whole package after each change, which takes 0.1 s to 0.3 s for a large one. It has
  no help for parameters and no colours by meaning, and nobody has used it in a real editor yet. If several problems are in a
  file, completion works as far as the part before the dot has a type.
- **Debuggers** see variables only in builds with `--debug`, made by Cranelift. Variables that live over a pause of a task are in
  its frame, and are not shown.
- **`opc bench`** measures time only, not instructions or memory.
- **ARM has only been seen in QEMU**, not on hardware. macOS gets no native code.
- **Without an operating system** (`docs/TARGETS.md`): an exhausted stack is not noticed, single tests run in the
  interpreter only, ARM programs do not start from EL3, and `sve` cannot be used.
- **Addresses have 64 bits** everywhere in the compiler, so there are no targets with 32-bit addresses.
- **Inline assembly** only as machine code; the interpreter refuses it. `opc build` needs the
  system's assembler for it, which comes with the C compiler.
- **Vectors** (`core.simd`) are arrays that LLVM turns into vector instructions. Cranelift uses single numbers for them, and
  so does code for kernels. Products of whole numbers are checked lane by lane, which is as slow as a loop; `wrapping_times` is not.
  An overflow names a line of the library, and the calls that led there.
- **At most 1 GiB** for one value, for all data of a program, and for a program in the interpreter (TD-077).
  Statics are calculated by the interpreter, which needs their size twice, so one static has at most half of that.
- **An exhausted stack** traps in the interpreter. Machine code ends with a segmentation fault instead (status
  139), at the page that guards the stack and without a message.
- **Windows.** Programs for it are tested in Wine only (`docs/TARGETS.md`, §10). `std.net` fails there, and `--debug` and Cranelift make nothing for it. The compiler itself was built on one machine with
  Windows, where the interpreter, packages, `opc test`, `lint` and `doc` work (2026-12-25). Whether `opc build` works there, with LLVM installed, was not tried, and
  the test suite has not run there.
- **C** (`docs/FFI.md`, §9). No `va_list`, and no functions in Opoka with a variable number of arguments. No types for `long double`,
  `_Complex` and vectors. `opc bind` leaves out macros with parameters, and reads no headers of C++. On x86-64, a parameter that is
  aligned to more than 16 bytes has to travel behind a pointer. Exceptions, panics and `longjmp` must not pass through functions of Opoka.
- **After a small change**, `--release` takes 1.5 s for 32,000 lines, twice as long as Rust, and the usual build 0.7 s. Checking and lowering go over the whole
  program on one processor. If a function changes that many others can reach, all of them are optimised again ([docs/PERFORMANCE.md](docs/PERFORMANCE.md), §4).
- **Checks that stay.** The optimiser proves that many checks cannot fail, but not those that need products of
  unknown numbers or the contents of memory. They cost time and can keep LLVM from using vectors for a loop.
- **The optimiser's choices** that a policy can change are only about inlining, repeating and guarding loops.
  Loops are not exchanged, split or turned around (`docs/OPTIMISER.md`, §11).
- **Release builds** use LLVM only if there is a Clang of version 16 or later; otherwise the compiler says that
  Cranelift makes the code, which is slower.
- **A failed index inside the library** names the library's line in machine code. The interpreter shows the calls that led there.
- **Draft specification.** Rules carry stable identifiers, so changes are traceable.
- **AI-generation claims are hypotheses.** Nothing yet measures how reliably
  models write Opoka (E2, RESEARCH §8).
- **Environment gaps** for later phases: no ARM hardware. New rewrite
  rules need Z3, which `pip install z3-solver` brings.
- **Verifiers check form, not meaning.** Code that is valid can still be wrong. The comparisons with the
  interpreter and with Rust look for that, on programs that people and generators have written.

## Limits of the v0.1 specification

- **Prose typing rules.** The type and ownership rules are precise prose, not formal judgments. So is the aliasing model for unsafe
  code (UNS-6), which the interpreter carries out.
- **One dependence for a `ref struct`.** Rust can give a struct several lifetimes. In Opoka all fields of a `ref struct` share
  one, so everything stays borrowed that any of them borrows from. For other types each place that borrows is told
  apart (TD-124).
- **E4 looked at signatures only**, not at whether bodies need `unsafe`.
- **Deallocation is not an effect** (EFF-12). Version 0.1 does not prevent an interrupt handler from
  freeing heap memory.
- **Deferred to later versions:**
  - closures whose results borrow from their captures;
  - user-defined arithmetic operators;
  - raw and multi-line strings;
  - loop and type invariants, and quantifier syntax;
  - type and block holes;
  - user-defined code generators;
  - thread-local storage;
  - implicit task cancellation;
  - explicit effect arguments;
  - opt-in unwinding.

## Limits of the Phase 3 tools

- **Fixes were measured on random damage**, not on the mistakes of models. Which mistakes models make, and
  whether the hints help them, is open until E2 runs.
- **The protocol was tested with scripts.** No model has used it. That is all that the maintainer's decision
  on E2 allows.
- **Dependencies follow names.** What a member such as `area` in `s.area()` refers to depends on a type, so
  it is only listed as possible.
- **Module text in memory.** The server stores nothing. A client that wants history keeps it.
- **OP-Bin is not compressed.** It is about as large as the text, and JSON about five times larger.
