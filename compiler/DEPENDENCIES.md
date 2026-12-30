# What the compiler depends on

Every dependency that a crate names, with its reason (TD-002). `Cargo.lock` pins the versions of these and of the packages that they
bring, 78 in all (2026-12-28). All of them may be used under MIT, Apache-2.0, Zlib, CC0, MIT-0 or the Unlicense; one has data under Unicode-3.0.
No crate of the compiler has `unsafe` code of its own.

| Package | Used by | Why |
|---|---|---|
| `cranelift-codegen`, `-frontend`, `-module`, `-object` 0.138 | `opoka-codegen-cranelift` | Machine code without another program. Most of the other packages come with it |
| `gimli` 0.33 | `opoka-codegen-cranelift` | Debug information in the form of DWARF |
| `blake3` 1.8, `pure` | `opoka-tree`, `opoka-query`, `opoka-opt`, `opoka-package` | Hashes of declarations, of kept results and of packages; in Rust alone, so that no C compiler is needed |
| `serde_json` 1 | the protocol, the language server, diagnostics, documentation, headers | JSON |
| `toml_edit` 0.25 | `opoka-package` | Manifests, which `opc add` changes without touching the rest |
| `rustc-hash` 2 | the later stages | Quick hash tables that are the same in every run |

`compiler/port`, the tool that translates the compiler to Opoka, uses the libraries of rust-analyzer, and `compiler/fuzz` uses `libfuzzer-sys`. Neither is
part of the compiler. Programs that Opoka builds contain none of these packages.
