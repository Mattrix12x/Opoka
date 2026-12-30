# Examples

Programs that run. From the root of the repository:

```sh
opc run examples/hello.op                 # in the interpreter
opc run --native examples/hello.op        # as machine code
opc build -o hello examples/hello.op      # an executable
opc test examples/calculator.op           # the tests inside a program
```

| Program | What it shows |
|---|---|
| [hello.op](hello.op) | The shape of a program: a module comment, an import, `main` and its effects |
| [words.op](words.op) | Counting words: `Vec`, `String`, views of text, sorting |
| [calculator.op](calculator.op) | A parser and evaluator: enums, `match`, failures with `fails` and `try`, tests |
| [primes.op](primes.op) | Threads in a scope that share a counter and a `Mutex` |
| [kitchen.op](kitchen.op) | Tasks that wait at the same time on one thread: `suspend`, `await`, a scope, results |
| [library/](library/) | A package of four modules: visibility, private fields, re-exports, contracts |

The file `NAME.out` beside a program holds what it writes to standard output and standard error, and its exit
status. A test compares both ways of running it with that file. `OPC_RECORD=1 cargo test` writes the files
anew.

Programs that show one part of the language each are in [specification/examples/](../specification/examples/).
