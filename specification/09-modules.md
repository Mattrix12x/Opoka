# 09. Modules, packages and names

*Draft 0.1. Normative, except where marked informative. The examples in §6 are normative test
cases.*

A program is a set of packages. A package is a tree of modules, and a module is one source file.
Imports are explicit, and every name in a module can be traced to one declaration. The
compiler can build each package, and analyse each module, in a fixed order computed from imports
that form no cycles (TD-029).

## 1. Packages

**MOD-1.** A **package** is a directory containing a manifest, `opoka.toml`, and a `src/` directory
of source files. The manifest is a TOML file with these tables, and nothing else:

| Table | Holds |
|---|---|
| `[package]` | `name`, `version` (MOD-19), `language`, which is `"0.1"` for this specification, `kind`, which is `"library"` or `"executable"`, and `unsafe` (MOD-3). Optional: `effects` (MOD-20) and `about`, a sentence |
| `[dependencies]` | each package that this one uses, and where it comes from (MOD-21) |
| `[features]` | the names that `@cfg(feature(..))` may test (MOD-22) |
| `[build]` | `inputs`, the files that compile-time code may read (CMP-5); `link`, libraries of the system (FFI-6); `targets`, the machines that the package is for; `fuel` (CMP-4) |
| `[lints]` | the level of a lint: `"off"`, `"warning"` or `"error"` |

A key that has no meaning is an error. *Checked by the build tool.*

**MOD-2.** A package name is lower_snake_case and is unique within a build. No package can have the name of
one that comes with the compiler. The dependency graph of packages is acyclic. *Checked by the build tool.*

**MOD-3.** A package whose manifest says `unsafe = false` must not contain an unsafe block, an unsafe
function, an unsafe trait or an unsafe impl. Tools report every unsafe region in a package and in
its dependencies, so a reviewer can find all of them (TD-031). *Checked by the compiler.*

## 2. Modules and paths

**MOD-4.** Each file under `src/` is a module, and its path follows the file's path:
`src/net/tcp.op` in package `web` is module `web.net.tcp`. The root module is `src/lib.op` for a
library and `src/main.op` for an executable, and its path is the package name. A module and a
directory of the same name may both exist, as `src/net.op` and `src/net/`. Module names are
lower_snake_case (SYN-46). *Checked by the build tool.*

**MOD-5.** The first segment of a path in `use` is a package name: the current package, by its own
name, or a dependency that its manifest lists, or one of those that come with the compiler. A dependency
of a dependency is not enough. There are no relative paths. A
freestanding package may depend only on `core` and on `alloc` with an allocator it provides
(MEM-26). *Checked by the compiler.*

**MOD-6.** The modules of a package import each other without cycles. If module `a` uses a name from
module `b`, then `b` must not use a name from `a`, directly or through other modules. Types that
refer to each other are declared in the same module. The packages `core`, `alloc` and `std`, which come
with the compiler, are exempt. *Checked by the compiler.*

Rationale: without cycles, every module can be checked after the modules it imports and before
the modules that import it. A change to a module affects only the modules above it, so
incremental compilation and caching by interface hash have a fixed order (ARCHITECTURE §3.4,
TD-018). The
cost is that mutually dependent code must share a file. Go makes the same choice for packages.
E8 measures the compile-time benefit, and the decision is revisited if mutually recursive
designs turn out to be common in practice.

## 3. Names and scopes

**MOD-7.** A module has one namespace for its items. Two items of a module cannot have the same name. Nor can two fields of a type, two variants of an
enum, or two generic parameters that are in scope together.
Enum variants live in their enum's namespace, and methods and associated items in their type's or
trait's. *Checked by the compiler.*

**MOD-8.** A name used in a module refers to the first match among:

1. the local bindings of the enclosing function;
2. the module's own items;
3. its `use` imports;
4. the prelude (MOD-9);
5. the package names that may start a path (MOD-5).

A `use` must not import a name that the module defines or already imports. Within one function, a
local binding must not reuse the name of another local binding or parameter that is still in
scope. A local binding may have the same name as an item, and inside its scope the local is the
one referred to. *Checked by the compiler.*

Rationale: forbidding a local from shadowing another local means each name inside a function
denotes one variable. Letting locals shadow items means that adding an item to a module never
breaks a function that happens to use the same local name (P6).

**MOD-9.** The prelude is fixed for each language version. In version 0.1 it holds:

- the primitive types;
- `Option`, `Result`, `Span`, `SpanMut`, `trap` and `assert`;
- `Box`, `String` and `Vec` from the library `alloc`, except in the modules of `core`, which stands
  below `alloc`;
- the traits `Copy`, `Clone`, `Drop`, `PartialEq`, `Eq`, `PartialOrd`, `Ord`, `Hash`, `Format`,
  `Default`, `Send`, `Sync`, `Fn`, `FnMut`, `FnOnce`, `Iterator`, `DoubleEndedIterator`, `ExactSizeIterator` and `IntoIterator`.

Everything else is imported by name. Importing a prelude name explicitly is allowed and changes
nothing.

**MOD-10.** A trait's methods can be called with method syntax only where the trait is in scope,
either imported or in the prelude (TYP-48).

## 4. Visibility

**MOD-11.** An item without a visibility modifier is visible only in its module. `internal` makes it
visible in the whole package, and `pub` makes it visible to every package that depends on its
package as well.

**MOD-12.** Fields have their own visibility, which defaults to the module. Constructing a struct
(SYN-35), and destructuring it with a pattern that names all its fields, require every field to
be visible. A type with private fields can therefore be created and taken apart only by its own
module, which is how a module keeps an invariant. A linear type relies on this to control who may
consume its values (TYP-31). *Checked by the compiler.*

**MOD-13.** A visible item's signature must not mention an item that is less visible. That covers its
parameter, result, error and field types and its bounds. Every name in a public interface can
then be named by the interface's users. *Checked by the compiler.*

**MOD-14.** `pub use` re-exports an item under the importing module's path as well, with the
visibility the `use` states. That visibility cannot exceed the item's own.

## 5. Builds

**MOD-15.** A build is deterministic. The same sources, manifests, dependency contents, compiler
version, target and options produce byte-identical outputs (P14, TD-021).

**MOD-16.** Packages that come from a repository are pinned by the hash of all their files in the lock file,
`opoka.lock`. Building never uses the network, and never runs anything that belongs to a package. Fetching is
a separate, explicit step, which writes the lock file. A package whose files do not have the hash is refused.
*Checked by the build tool.*

**MOD-17.** An executable's root module defines `fn main()`, with any effects and optionally a
`fails` clause (ERR-14). A freestanding executable instead marks its entry point with `@entry` and
provides a `@trap_handler` (chapter 10).

**MOD-18.** Functions marked `@test` may be defined in any module. The test tool runs them, and they
are not part of a normal build. A test takes no parameters, returns `()` and may fail (ATT-5).

**MOD-19.** A version is three numbers, `major.minor.patch`. A later version can stand for an earlier one if
the first number that is not zero is the same: `1.4.0` for `1.2.3`, and `0.3.5` for `0.3.1`, but not `0.4.0`.
A manifest names the oldest version that will do, and a build has one version of each package: the latest
of those that any manifest asks for. If one of them cannot stand for the others, there is no build. A version
that nobody asks for is never chosen, so nothing changes until a manifest does. *Checked by the build tool.*

**MOD-20.** A manifest may list the `effects` that the package has at most. Then no signature, no function type
and no clause in it may mention another one. Fetching refuses a new version that may have more effects than the
one in the lock file, or unsafe code where that had none, until the user accepts it. *The list is checked by the
compiler, and new versions by the build tool.*

Rationale: with `unsafe = false` and `effects = ["alloc", "trap"]`, a package cannot read a file, open a
connection or start a program, whoever wrote it and whatever it says about itself. Most attacks through
dependencies are new versions that do what the old ones did not.

**MOD-21.** A dependency comes from a directory, `{ path = "../shapes" }`, or from a Git repository,
`{ git = "https://example.org/shapes.git", version = "1.2.0" }`, where the tag `v1.2.0` is the version `1.2.0`.
What comes from a repository can itself only depend on repositories. All manifests of a build must agree where
a package comes from, but a path in the manifest of the package that is built counts for all of them. A
dependency can also name `features`, and leave out those that are on by themselves with `default = false`.
*Checked by the build tool.*

**MOD-22.** Each entry of `[features]` is a feature with the list of others that it turns on, such as
`fast = []` and `full = ["fast"]`. A feature is on in the whole build if anybody asks for it. `default` stands for
those that are on if nobody says otherwise. Features should only add things, because a package cannot know who else
turns them on. *Checked by the build tool.*

## 6. Examples

**Example 1: a public function that exposes a private type.** Callers in other packages could not
name the result type.

```opoka
// rejects: MOD-13
struct Secret {
    value: u32,
}

pub fn reveal() -> Secret {
    return Secret(value: 7);
}
```

**Example 2: a local that reuses a parameter's name.**

```opoka
// rejects: MOD-8
fn normalise(text: str) -> usize {
    let text: usize = text.len();
    return text;
}
```

**Example 3: a local named like an item, accepted.** Inside `scaled`, `factor` is the parameter.

```opoka
// accepts
fn factor() -> u32 {
    return 3;
}

fn scaled(factor: u32, x: u32) -> u32 {
    return factor * x;
}
```
