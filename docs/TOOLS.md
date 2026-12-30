# Packages and tools

Everything is in one program, `opc`. Each command works on the package that the current directory is in, on another one
by its directory, or on files. Those that find something take `--json` for agents and other programs.

| For | Command |
|---|---|
| a new package | `opc new NAME`, `opc new --library NAME` |
| problems | `opc check`, `opc fix` |
| remarks | `opc lint`, `opc lint --fix` ([LINTS.md](LINTS.md)) |
| form | `opc fmt --write` |
| tests | `opc test` |
| measurements | `opc bench` |
| documentation | `opc doc`, `opc doc --test` |
| a program | `opc run`, `opc build`, `opc build --release` |
| other packages | `opc add`, `opc remove`, `opc update`, `opc fetch`, `opc tree`, `opc audit` |
| editors | `opc lsp` |
| agents | `opc serve`, `opc call METHOD`, `opc guide`, `opc explain CODE` |

## 1. A package

`opc new shop` makes this directory:

```
shop/
  opoka.toml       the manifest
  src/main.op      the module `shop`, with `main`; a library has src/lib.op
```

`src/orders.op` is the module `shop.orders`, and `src/orders/tax.op` is `shop.orders.tax`. The manifest says the rest
(chapter 09 of the specification):

```toml
[package]
name = "shop"
version = "0.1.0"            # three numbers
language = "0.1"
kind = "executable"          # or "library"
unsafe = false               # then the compiler refuses `unsafe` in it
effects = ["alloc", "io", "trap"]   # optional: what its functions may do at most

[dependencies]
money = { path = "../money" }
table = { git = "https://example.org/table.git", version = "1.2.0" }

[features]
default = ["colours"]        # on unless somebody says --plain
colours = []                 # asked for by `@cfg(feature("colours"))`
everything = ["colours"]     # turns on others

[build]
inputs = ["data/*.txt"]      # files that `core.build.embed("data/a.txt")` may read
link = ["z"]                 # libraries of the system
targets = ["x86_64-linux", "aarch64-linux"]   # for `opc check --all-targets`

[lints]
missing_docs = "warning"     # "off", "warning" or "error"
```

What `opc build` makes is in `build/debug/` or `build/release/`, and for another machine in `build/TARGET/..`.

## 2. Packages of others

```sh
opc add money --path ../money
opc add table --git https://example.org/table.git               # the latest version
opc add table --git https://example.org/table.git --version 1.2.0
```

A package comes from a directory or from a Git repository, where the tag `v1.2.0` is version 1.2.0. There is no
central place where packages are published.

- **Which version.** `version = "1.2.0"` means that one or a later one that fits: with the same first number, or with
  the same second one while the first is 0. If several packages ask for one, the *oldest* version is taken that is enough for all.
  So a build changes when somebody runs `opc update`, and not when somebody publishes something.
- **`opoka.lock`** has the version of each package, its commit and a fingerprint of all its files. It belongs into
  the repository. If a file differs from its fingerprint, nothing is built.
- **Nothing runs when a package is fetched or built.** There are no build scripts. The files are read out of the repository
  without a checkout, so its hooks and filters never run, and links out of the package are refused.
- **What a package can do.** Its manifest says whether it has unsafe code and may list its effects, and the compiler holds
  it to that. If a new version may do more than the old one, `opc update` stops until you agree with
  `opc fetch --accept NAME`. `opc audit` lists every unsafe block and foreign function with its reason.
- Only `opc add`, `opc update` and `opc fetch` use the network.

A module can import only packages that its own manifest lists (MOD-5). The packages `json`, `parse`, `compress`, `crypto`
and `unicode` come with the compiler and need no line.

Not there: workspaces, optional dependencies, features of dependencies, a version that is found in a subdirectory of
a repository, and signatures.

## 3. Tests

A function with `@test` is a test. It passes if it returns.

```sh
opc test                        # all, several at a time, in the interpreter
opc test --only orders          # those with `orders` in their name; may be repeated
opc test --native               # as machine code
opc test --json                 # one object: names, results, seconds, and what each wrote
opc test --list                 # only the names
opc test --timeout 5            # seconds for each; 60 if nothing is said
```

The interpreter notices undefined behaviour, and it tries tests with threads in many orders ([THREADS.md](THREADS.md)).
What a test writes is shown if it fails, or with `--show`. `std.test` makes random inputs, and a failed
`assert(a == b)` shows both values.

## 4. Measurements

```opoka
use std.bench;

@bench
fn sorting() effects [alloc, block, io, trap] {
    let given: Vec[u32] = (0_u32..1000).map(fn (n: u32) -> u32 {
        return n.wrapping_mul(7919) & 1023;
    }).collect();
    bench.measure("sort 1000 numbers", fn [&given] () effects [alloc, trap] -> Vec[u32] {
        var v: Vec[u32] = given.clone();
        v.span_mut().sort();
        return v;
    });
}
```

`opc bench` optimises the program and runs the closure so often that each sample takes 5 ms. It goes through all
measurements three times, so that a disturbance does not hit one alone, and shows the median of 30 samples with the range in
which it lies with a certainty of 95 %.

`opc bench --save before.json` keeps the samples, and `opc bench --against before.json` compares later ones with them.
It says `faster` or `slower` only if a rank test gives less than 0.1 % for chance, and both the median and the
quieter quarter of the samples moved by more than 3 %. Everything else is `no change`.

## 5. Documentation

`opc doc` describes what others can use, from the declarations and the `///` comments above them. `//!` at the top
of a file describes the module. It makes pages in `build/doc/` that need no server. `opc doc --json` gives the same as data and
`opc doc --text` as text for a model. `opc doc --library -o DIRECTORY` does it for the library.

An example between ```` ```opoka ```` and ```` ``` ```` in a comment is a program, or the inside of a function. `opc doc --test`
checks and runs each of them. One that starts with ```` ```opoka check ```` is only checked.

## 6. Editors

`opc lsp` speaks the Language Server Protocol on standard input and output. An editor that can start a language server needs
that command and the ending `.op`. It gets problems while you type, with their fixes; remarks once there are no problems;
what a name is, where it comes from, and everything that uses it, also in the library; new names for things, tried
on the whole package first; completion; the outline; and the canonical form.

It has been tested with a client that plays an editor (`compiler/crates/opoka-driver/tests/lsp.rs`), and not yet in a real
one.

## 7. For agents and other programs

- `opc check --json` gives each problem with its rule (`code`), its kind (`category`), the place, a sentence, a hint, and
  fixes as replacements of bytes. `--explain` adds the text of the rule and the context: the lines around, the declaration without
  its body, and what it uses.
- `opc check --sarif` and `opc lint --sarif` write SARIF 2.1.0, which code hosts and many tools read.
- `opc serve` keeps the program in memory and takes structured edits (chapter 14 of the specification).

## 8. Debuggers

Functions and lines are known to GDB and LLDB in every build. With `opc build --debug`, variables stay in memory while their
function runs, and the debugger shows them with their types:

```
(gdb) print shape
$1 = {is = square, circle = {radius = 9}, square = {side = 9, name = {pointer = 0x4020 "abc", length = 3}}}
```

Of an enum, a debugger shows all variants, and `is` says which one counts. `--release` and LLVM give no variables.

## 9. What is kept between builds

The compiler keeps results in the user's cache: which declarations are without problems, by what they depend on; the
machine code of each function, or with `--release` of each part of a large program, by what it was made of; and all object files
of a build, so that one in which nothing has changed only links. After a change, only what depends on it is looked at again
([ARCHITECTURE.md](ARCHITECTURE.md) §3.4). `opc clean` forgets it, and `OPC_CACHE=off` keeps nothing. With `OPC_RECHECK=1`,
`build --release` does again what it has kept of the optimiser's work, and stops at any difference.

`opc build --times` says how long each part of a build takes:

```
   447.2 ms  check
   297.8 ms  lower to LIR
  1931.1 ms  optimise
  2022.9 ms  make machine code
    17.8 ms  link
```
