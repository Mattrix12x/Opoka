# Opoka

Opoka is a compiled systems programming language made for code that an AI writes and a person has to trust. It is memory-safe, has no
garbage collector, and shows in the signature of each function how it can fail and what it touches. *Opoka* is Polish for bedrock.

**This is an experiment.** It works, it is tested hard, and it is not ready for anything that matters: nobody but its author has used it for
a real program. [docs/MATURITY.md](docs/MATURITY.md) says honestly, question by question, what can be relied on.

```rust
//! Reads numbers and prints their average.

use std.io;

@derive(Copy, Clone, Format)
enum Bad {
    empty,
    no_number(usize),
}

/// The promise of this function: it can fail in these two ways, and it touches nothing outside.
fn average(text: str) fails Bad -> f64 {
    var sum: f64 = 0.0;
    var count: usize = 0;
    for word in text.split_whitespace() {
        count += 1;
        sum += word.parse[f64]() catch _ => fail Bad.no_number(count);
    }
    if count == 0 {
        fail Bad.empty;
    }
    return sum / f64.from(u32.truncate(count));
}

fn main() effects [io, trap] {
    for text in ["3 4 5", "", "1 two 3"] {
        let result: f64 = average(text) catch why {
            io.println(f"cannot say: {why}");
            continue;
        };
        io.println(f"the average is {result}");
    }
}
```

If somebody, or an agent, later adds a line to `average` that prints something, the compiler does not let it pass in silence:

```text
error[EFF-6]: this call of `println` has the effect `io`, which this function does not declare
  --> average.op:16:9
   |
16 |         io.println(f"reading {word}");
   |         ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
   = hint: declare `effects [io, trap]`
   = fix (auto): declare `effects [io, trap]`
   = in: average.average body/stmts[2]/body/stmts[0]/expr
```

## What is here

- **A compiler in one program**, `opc`: it checks, runs, builds, formats, lints, tests, measures and documents, and it is a language server.
- **An interpreter that notices undefined behaviour**, data races and orders of threads that go wrong.
- **Native programs** for Linux on x86-64 and ARM (emulated so far), and for machines without an operating system. On 17 programs they are
  [as fast as those of C and Rust](docs/PERFORMANCE.md), with all checks.
- **Messages for machines too:** each has a place that stays right when lines move, and many have a fix that `opc fix` applies.
- **A library** with collections, text, Unicode, files, sockets, threads, JSON, compression and cryptography (which nobody else has reviewed).
- **A second compiler, written in Opoka**, which compiles itself: three stages, equal bit for bit ([docs/SELFHOSTING.md](docs/SELFHOSTING.md)).

## How it was made

A person had the idea, set the rules, and decides. **Nearly everything in this repository was written by Claude, an AI model of Anthropic**: the language,
the compilers, the library, the tests and this text. Anthropic has nothing else to do with the project. We say this first because you should know it before you read on, and because it is the
question that Opoka asks: how can one trust code that nobody wrote by hand?

The answer that is tried here is not to trust it. Random programs are compared with Rust, GCC and Clang by the hundred thousand, rules of the optimiser are proved,
and mistakes are planted on purpose to see whether the tests find them. [docs/TESTING.md](docs/TESTING.md) has the numbers, and also what was found
too late. The history before the first publication is not here; [CHANGELOG.md](CHANGELOG.md) has what happened.

## Where to begin

| Where | What |
|---|---|
| [docs/GUIDE.md](docs/GUIDE.md) | The language in a few pages, enough to write programs; `opc guide` prints it |
| [docs/](docs/) | Research, design philosophy, architecture, technical decisions, the intermediate representations, the optimiser, [threads and tasks](docs/THREADS.md), [the targets](docs/TARGETS.md), [code in other languages](docs/FFI.md), [packages and tools](docs/TOOLS.md), [testing](docs/TESTING.md), [performance](docs/PERFORMANCE.md), and [the plan of the library](docs/LIBRARY.md) |
| [specification/](specification/) | The language specification, machine-readable grammar and checking tools |
| [compiler/](compiler/) | The Rust workspace: the compiler, the protocol server and `opc` |
| [stdlib/](stdlib/) | The library in Opoka: `core`, `alloc`, `std`, and the packages `json`, `parse`, `compress`, `crypto` and `unicode` |
| [examples/](examples/) | Programs that run, with what they write |
| [web/](web/) | For programs with pictures and sound, in a browser or in a window: the package `page`, its two other sides (`host.js`, `page_windows`), `make.py`, which makes one HTML file or one `.exe`, text and boxes (`flat`), solid things that fall and collide (`solid`), and sounds and music (`tone`) |
| [tests/](tests/) | Tests in Opoka, and tools that compare Opoka with Rust |
| [benchmarks/](benchmarks/) | Kernels in Opoka and C, and a search for better decisions of the optimiser |
| [selfhost/](selfhost/) | The compiler in Opoka, which compiles itself ([docs/SELFHOSTING.md](docs/SELFHOSTING.md)) |
| [docs/MATURITY.md](docs/MATURITY.md) | How far Opoka can be trusted, question by question |
| [ROADMAP.md](ROADMAP.md) | Phases and exit criteria |
| [IMPLEMENTATION_STATUS.md](IMPLEMENTATION_STATUS.md) | What is specified, implemented and verified |
| [CHANGELOG.md](CHANGELOG.md) | Milestones |
| [KNOWN_LIMITATIONS.md](KNOWN_LIMITATIONS.md) | Read this before you try something large |

## Using the tools

```sh
cd compiler && cargo build --release   # needs Rust 1.97 or newer; the binary is target/release/opc

opc new shop                           # a package; in its directory, the commands below need no files
opc run examples/hello.op              # check a program and run it in the interpreter
opc run --native examples/library      # the same as machine code; a directory is a package
opc build -o hello examples/hello.op   # an executable; needs a C compiler for linking
opc build --release -o hello examples/hello.op   # the same, optimised; faster still if there is a clang
opc test FILE...                       # run the tests in the files
opc check FILE...                      # report every problem, with fixes
opc fix FILE...                        # apply the fixes that are certain
opc lint FILE...                       # what is allowed and most likely not meant
opc bench FILE...                      # run the measurements
opc doc FILE...                        # pages about what others can use
opc lsp                                # the language server for editors
opc emit examples/hello.op             # the program as LIR, close to the machine; --mir shows its graphs
opc build --target aarch64-linux -o hello examples/hello.op   # for another machine; `opc targets` lists them
opc build --shared --target wasm64-none -o NAME.wasm FILE...   # a module for a page in a browser
opc build --target x86_64-windows -o hello.exe FILE...   # for Windows, also from Linux; `--window` for programs without a console
opc build --shared -o libname.so FILE...   # a library for C programs; also --archive and --object
opc bind zlib.h -o zlib.op             # declarations from a C header (needs Clang); then `opc run main.op zlib.op -l z`
opc header FILE... -o name.h           # a C header for what the files export
opc explain MEM-5                      # the rule behind a diagnostic
opc guide                              # the language in a few pages, enough to write programs; also `opc guide threads`
opc serve                              # the AI Interaction Protocol on standard input and output
```

On Windows, in PowerShell, one line at a time. `build`, `--native` and `--release` need LLVM there (`clang` and `lld-link`); so far they have
only been tried on Linux with `--target x86_64-windows`:

```powershell
cd compiler
cargo build --release
cd ..
.\compiler\target\release\opc.exe run .\examples\hello.op
```

An agent that starts `opc serve` can learn the rest from the server. This asks for every method with its
parameters:

```json
{"jsonrpc": "2.0", "id": 1, "method": "describe"}
```

`cargo test` in `compiler/` compares the Rust code with the reference checker, so it needs `python3`.

## Checking the specification

```sh
python3 specification/tools/opspec.py check      # grammar is LL(1); examples parse; invalid ones are rejected
python3 specification/tools/opspec.py lark --verify   # export the grammar to Lark and parse every example with it
python3 specification/tools/opspec.py next FILE       # is FILE a valid unfinished program, and what may come next?
```

The protocol's conformance suite runs against any server:
`python3 specification/tools/replay.py compiler/target/release/opc serve`.

The research experiment E1 reproduces with
`cd docs/research/experiments/e1-notation-tokens && npm ci && node measure.mjs`, and E4 as described in
[its README](docs/research/experiments/e4-ownership/README.md).

## Taking part

Reports of mistakes are very welcome, and pull requests are not accepted for now: see [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

`MIT OR Apache-2.0`, as you like ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)). The tables of Unicode have
[their own](LICENSE-UNICODE), and [THIRD_PARTY.md](THIRD_PARTY.md) says what else comes from others.
