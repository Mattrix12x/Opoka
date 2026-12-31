# What comes from others

**In this repository**

- The tables in `stdlib/unicode/src/tables.op` and `tables_nf.op` (and their copies in `selfhost/data`) are made from the
  Unicode Character Database 17.0.0 of Unicode, Inc. The licence is in [LICENSE-UNICODE](LICENSE-UNICODE). `tests/tools/unicode_tables.py` writes them.
- The font in `web/flat/fonts` is JetBrains Mono, © 2020 The JetBrains Mono Project Authors, with fewer characters than the original. Its licence is the SIL Open Font License 1.1, in
  `web/flat/fonts/OFL.txt`. It becomes part of every program that uses `flat.MONO`.
- Everything else was written for this project. Much of the library follows the interfaces of Rust's standard library, whose documentation is public, and the tests
  compare the two. None of its code was copied on purpose. An AI wrote this from what it has learned, so if you find something here that is yours, please say so. `compiler/port` reads the sources of Rust's library to find out types, and copies nothing from them.

**Needed to build the compiler, but not in this repository**

Cargo fetches these packages, each with its own licence: Cranelift and its parts (Apache-2.0 with the LLVM exception), `blake3` (CC0-1.0 or Apache-2.0),
`rustc-hash`, `object`, `mimalloc` and others (MIT or Apache-2.0, or MIT), `foldhash` (Zlib), and `unicode-ident` (also Unicode-3.0). `cargo metadata` lists them all. None has a copyleft licence.

**Tools that are only started, if you have them:** Clang and LLVM, a C compiler for linking, and QEMU.
