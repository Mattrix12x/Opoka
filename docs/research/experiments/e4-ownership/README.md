# E4: can Opoka's dependence clauses express the borrows of systems code?

This experiment tests hypothesis H3 of [RESEARCH.md](../../../RESEARCH.md) §8: value semantics and views
with declared dependence express at least 95% of the borrowing patterns in systems code without
`unsafe`. It was run on 2026-12-22 and led to decision TD-053.

## Method

The program in `src/main.rs` reads the function signatures and type definitions of Rust crates and
puts each one that contains a borrow into one class, the hardest that applies. The classes say what a
caller has to know: which argument a result borrows from, or whether it borrows from something behind
that argument. A signature is the right place to look, because it is where Rust and Opoka both state
what depends on what.

The corpus is 27 crates that work without the standard library: parsers, collections, drivers and
protocols, and allocators. Together they have 359,553 lines.

## Result

| Class | Count | Share | In Opoka before | Now |
|---|---:|---:|---|---|
| function: borrows only in parameters | 7,934 | 69.3% | yes | yes |
| function: stores one argument in another | 79 | 0.7% | `&mut self in item` | same |
| function: result borrows from an argument | 1,941 | 17.0% | `in p` | same |
| function: result borrows what `&self` borrows | 572 | 5.0% | no | `in *self` |
| function: result borrows what `&mut self` borrows | 136 | 1.2% | no | `in *self` |
| function: the same, in an iterator | 115 | 1.0% | no | `in *self` |
| function: result borrows from no argument | 81 | 0.7% | `static T` | same |
| type: one lifetime | 378 | 3.3% | `ref struct` | same |
| type: several lifetimes | 121 | 1.1% | `ref struct`, one dependence | same |
| function: closure that returns a borrow | 7 | 0.1% | no | no |
| function or type: borrow in heap memory | 70 | 0.6% | no, by design (MEM-22) | no |
| trait: lifetime parameter | 10 | 0.1% | no | no |
| **all** | **11,444** | | **92.0%** | **99.2%** |

Before the change, coverage was below the 95% that H3 asks for. Nearly all of the gap is one pattern:
823 functions, 29% of the 2,845 whose result borrows, return something that lives behind the
reference they are given, such as `fn next(&mut self) -> Option<&'a T>` and `fn name(&self) -> &'data str`.

`in p` cannot stand in for this. With `&mut self` it allows one result at a time. With `&self` a caller
cannot return the result when `self` is a local variable.

## What the numbers do not say

- They are about signatures. Whether a body can be written without `unsafe` was not tested. Some of these
  bodies need it in Rust too.
- A value in Opoka has one dependence, where Rust can give a type several lifetimes. In 127 functions
  (1.1%) the result needs only some of the lifetimes behind its argument, and Opoka keeps the others
  alive as well. Often the inner view can be held as a copy instead of behind a second reference.
- 364 associated types are borrows, mostly the `Item` of an iterator. The specification does not say yet
  how an associated type can be a ref type. The iteration protocol has to settle that (ROADMAP.md, Phase 4).
- Code that macros generate is not counted, and two types with one name in one crate that differ in
  their lifetimes are counted as having none.
- Libraries that work without the standard library borrow more than applications do, and store less on
  the heap.

## Repeating it

Put these dependencies into an empty crate and run `cargo vendor vendor`:

```toml
nom = "=8.0.0"
winnow = "=0.7.15"
httparse = "=1.10.1"
gimli = "=0.32.3"
object = "=0.37.3"
minicbor = "=1.1.0"
csv-core = "=0.1.13"
heapless = "=0.9.4"
smallvec = "=1.16.7"
arrayvec = "=0.7.9"
hashbrown = "=0.17.2"
indexmap = "=2.15.0"
slab = "=0.4.12"
tinyvec = "=1.13.3"
smoltcp = "=0.12.0"
usb-device = "=0.3.3"
virtio-drivers = "=0.11.0"
x86_64 = "=0.15.5"
uart_16550 = "=0.3.2"
embedded-sdmmc = "=0.8.2"
bbqueue = "=0.5.1"
embedded-hal = "=1.0.0"
linked_list_allocator = "=0.10.6"
buddy_system_allocator = "=0.11.0"
talc = "=4.4.3"
bumpalo = "=3.20.4"
typed-arena = "=2.0.2"
```

Then run `cargo run --release -- vendor/nom vendor/winnow ...` here. `results.txt` has the output, by crate.
`E4_SHOW=4` also lists examples of class 4.
