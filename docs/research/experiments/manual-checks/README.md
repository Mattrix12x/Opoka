# Manual checks: agents that see Opoka for the first time

**This is not evidence for E2.** Experiment E2 (`docs/RESEARCH.md`, §8) needs live runs with fixed settings, many tasks
and a comparison, and it is blocked by the maintainer's budget decision. Here the maintainer pastes a prompt by hand into free
chats. The models, their versions and their settings are what the chats say, nobody knows whether they had tools, and 12
small programs are few. What it can show is which mistakes agents make, and whether the compiler's messages are enough
to repair them.

Each round is one message. It teaches the language, asks for programs, and shows broken ones with the compiler's
messages. Everything in it is checked when it is made: my own solutions pass the hidden tests, the broken programs do
not, and the messages are what the compiler really says.

```sh
python3 manual.py make round2                      # checks everything and writes round2/prompt.txt
python3 manual.py score round2                     # what each agent got right, which rules it broke, and its notes
python3 manual.py errors round2 round2/replies/NAME.txt   # a second message for this agent, with the errors in its answer
```

| In each round | |
|---|---|
| `prompt.txt` | what was sent |
| `template.txt`, `what.txt`, `broken/` | what the prompt is made of; the guide of round 2 is `docs/GUIDE.md` |
| `solutions/`, `tests/` | not in the prompt: one right answer for each part, and the hidden tests |
| `replies/` | what the agents wrote. These files are not in this repository, because other companies' models wrote them. The tables below have what they showed |
| `repair/`, `repaired/` (not here either) | the second message for each agent, and what it wrote then |

A round that has answers keeps the prompt that was sent, so `make` leaves it alone. Scores change with the language: a
score says how the answers do with the compiler that is used for it.

Answers are programs from strangers, so they only run in the interpreter, and not at all if they contain `unsafe` or
`extern`. In round 1 they had none, and also ran as machine code.

## Round 1, 2026-12-23

A guide of two pages, six programs to write (a sum of digits, words in the opposite order, a stack machine, matrices, a
trait, a search tree) and six to repair. The prompt was made by commit `85de27f`.

| | DeepSeek (`deepseek-flash`, "DeepSeek Harness") | Gemini ("auto") | GPT-6 ("max output") |
|---|---|---|---|
| written, right at once | 6 of 6 | 6 of 6 | 6 of 6 |
| repaired, right at once | 6 of 6 | 6 of 6 | 6 of 6 |

All 36 programs also gave the right result as machine code, with and without the optimiser, through both backends, and
each hidden test failed when it was changed on purpose. The result says two things: a short guide is enough to teach the
language for programs of this size, and the round was too easy to show where the limits are.

What the agents had to guess, and what became of it:

| Note | From | Now |
|---|---|---|
| whether `match` on `&mut` lets one change the parts | all three | `docs/GUIDE.md`, rule 14, and a program that does it |
| how `usize` and `u64` become an `f64` | all three | a table of all conversions in the guide |
| the advice in `r5` divides whole numbers and gives a wrong average | DeepSeek | the compiler now proposes to convert both sides |
| "doubles the topmost" is ambiguous | DeepSeek, GPT-6 | a mistake in my task, not in the language |
| whether `String` can stand in an f-string, whether `""` fits a result that borrows, at what `split` splits | one each | said in the guide |
| no way to make a `Vec` of `n` equal values | Gemini; all three wrote a loop | for Phase 9 |

So the guide became part of the compiler: `opc guide` prints it, and the method `guide` gives it to every agent.

## Round 2

2026-12-23. Harder: the whole guide, six programs with closures, effects as parameters, iterators over views, trait
objects and values that cannot be copied; five programs to repair, some with several mistakes or one that only shows
while they run; and one to translate from Rust. The prompt was made by commit `47daf32`. The agents finished in the
order Gemini, GPT-6, DeepSeek.

| Right, of 12 | DeepSeek (`deepseek-flash`) | GPT-6 | Gemini ("auto") | together |
|---|---|---|---|---|
| at once: written, repaired, translated | 4 + 4 + 1 | 5 + 4 + 1 | 4 + 3 + 0 | **26 of 36** |
| after `opc fix`, without asking the agent | 11 | 11 | 7 | 29 |
| after one more message with the errors in its own answer | 12 | 12 | 11 | **35** |
| the first answers, with the language as it is now | 11 | 12 | 9 | **32** |
| the same after `opc fix` | 12 | 12 | 10 | 34 |

The last two lines say less than they seem to: the language was changed after these answers, and because of them. Only
a new round with other tasks can show whether it is easier now.

| Mistake | Where | What became of it |
|---|---|---|
| a function for closures without `ref`, given one that borrows (TYP-30) | all three: `r3` | such a parameter takes borrows by itself (TD-090) |
| `Box` was not imported (MOD-8) | DeepSeek, GPT-6: `5` | it is in the prelude (TD-092) |
| `fn [&mut action]`, where `action` is a parameter `&mut F` (MEM-10) | Gemini: `6` | that is right now (TD-091) |
| `catch r => { .. }`, an arrow before a block (SYN-15) | Gemini: `5` | the message says it, with a certain fix |
| `f(x) catch _ { }` for a call without a result (ERR-6), in the second answer | Gemini: `5` | that is right now (TD-092) |
| `effects` before `fails` (SYN-9) | DeepSeek: `1` | stays, with a certain fix |
| `u16.from(x)` for a `u32` (TYP-44) | Gemini: `r5` | the message now names `truncate` and `saturate` |
| a number that is too large stops the program instead of failing: the only wrong result | Gemini: `t1` | the guide now names `core.num.parse_u64`, which fails |

From the notes: all three wrote bytes as bare numbers such as `48`. Now there are byte literals, `b'0'` (TD-093), and
the guide says how to read bytes. It also says how to call what is behind `&F`, which functions need no import and which
no `alloc`, and shows a function that is generic over failures and effects, a handler with a block, and how to keep a
closure.

## Round 3

2026-12-24. Six larger programs, 50 to 300 lines each, that read standard input: counting words, a calculator with variables,
a bank, a maze, a generic sorted map, and SHA-256. The same three agents. `round3/judge.py` compares them with short programs
in Python on 13 to 17 inputs each. What the maintainer saw as their names: DeepSeek in the
browser, which does not say which model it is; the ChatGPT app with "Luna 6 extra high"; and the Gemini app, without a model
name. All three were free. DeepSeek's maze is missing in the file that arrived, so there are 17 programs.

| Right, of 17 | DeepSeek, of 5 | GPT | Gemini | together |
|---|---|---|---|---|
| exactly as written | 0 | 0 | 0 | **0** |
| without the mistake of the prompt | 0 | 2 | 3 | **5** |
| the same after `opc fix` | 0 | 5 | 4 | 9 |
| with the language as it is now | 0 | 5 | 5 | **10** |
| the same after `opc fix` | 0 | 5 | 6 | **11** |

The prompt told them to read with `io.read_all()`, and neither it nor the guide said that this gives a `Vec[u8]` and can fail. All
17 programs had that line wrong. Every program of these first answers that the compiler accepted was also right. As in
round 2, the lines about the language of today are flattered, because it was changed after these answers and because of them.

| Mistake | Where | What became of it |
|---|---|---|
| `io.println("text")` without the `f` | GPT, Gemini, DeepSeek | right now (TD-120) |
| `x => return y,` in a `match` | Gemini, DeepSeek | right now, a short form for the block (TD-119) |
| `f"{*v}"` | GPT, Gemini, DeepSeek | right now (TD-119) |
| a `&Box[T]` where a `&T` is expected | Gemini, DeepSeek | right now (TD-120) |
| `*boxed` or `boxed.field` to move something out of a `Box` | Gemini, GPT | `into_inner()` is in the guide, with a certain fix for `*boxed` |
| `text.as_bytes()` of a `String` | GPT, DeepSeek | there is such a method now |
| `E.unknown(n)` for a field called `name` | DeepSeek | a certain fix |
| no `alloc` in a private function | Gemini, DeepSeek | the fix is certain now, if there is no clause |
| `Vec[str]`, although rule 13 says that it is wrong | DeepSeek, twice | the first question for Phase 9 |
| `S1` as a variable, `var` as a variant, `u64.from` of an `i64`, two borrows of one `Vec` | DeepSeek | its own mistakes; the message about `S1` is better |
| `Option[i64>` | GPT, twice | its own mistake |

One more message followed for the two agents with open problems, with their programs after `opc fix` and the errors that were left
(`round3/repair`, `round3/repaired`). DeepSeek's maze came with it, so there are 18 programs now.

| Right, of 18 | DeepSeek | GPT | Gemini | together |
|---|---|---|---|---|
| after the second message, as written | 2 | 5 | 5 | 12 |
| the same after `opc fix` | 3 | 6 | 6 | **15** |

What stayed wrong is all DeepSeek's. Its SHA-256 compiles and **stops with an overflow**, because it adds with `+`; the guide now says that
hashes need `wrapping_add`. Its calculator takes `1 = 2` for an assignment, although the task says that names are made of letters. And its
map has a parameter `&mut fn(&K, &V)`, for which the compiler had an error without any advice; now it shows the generic form.
So a program that compiles is not always right: one stopped with a trap, and one printed a wrong line without a word.

`opc fix` also stopped too early: when the same mistake was in two functions, it took its own correct repair back.

From the notes: the guide now lists `~`, `rotate_right`, formats such as `{x:08x}`, what `parse_i64` accepts, and that texts have an
order. Still missing, and wanted by more than one agent: a hash map, sorting by a key or a function, and lists of views.

## Round 4: the same programs in Opoka and in Rust

Done 2026-12-25. This is no evidence for E2: three free chats, by hand, once. Six new tasks (`round4/tasks.txt`): visits of web pages, a generic cache that forgets what
was not used, a small Lisp with closures, a text editor with undo, a plan for workers, and a binary format with nested records.
Each agent gets the same tasks twice, in two new chats: with `prompt-opoka.txt`, which has the guide, and with `prompt-rust.txt`, which has
no guide, because the agents have learned Rust from millions of programs.

`round4/judge.py` compares each program with a short one in Python on 43 to 71 inputs: the example, hard ones, and random ones. What it counts:
right as written; the same after `opc fix`, for Opoka; and right after one more message with the compiler's errors, for both languages.
Answers in Opoka run in the interpreter. Those in Rust run as machine code, so the judge first refuses any that could reach files, the network or
raw memory, and then runs them without rights.

What this can show: which mistakes are left in Opoka's first contact, against a language that everybody knows. What it cannot show: that one
language is better. There are three agents and 36 programs, the author of Opoka chose the tasks, and Opoka has a guide of 27 kB in the prompt.

Before sending, all tasks were solved in both languages (`round4/solutions`), by the author of Opoka. The first drafts in Rust compiled and were right.
Of those in Opoka, written from the guide alone, 3 of 6 compiled. Each draft that compiled was right at once. The mistakes: `&&T` for a borrow of a borrow, a
closure for `bytes()` that takes `&u8` instead of `u8`, a struct with views that was not a `ref struct`, fields in another order, `catch` for
`String.from_utf8`, which gives an `Option`, and a block after `orelse`, which is right now (TD-151).

### The first answers

`round4/replies`. The user does not know more about the models than in round 3: ChatGPT's app, DeepSeek in the browser, and Gemini's app. 18 programs in each language:

| | GPT | Gemini | DeepSeek | together |
|---|---|---|---|---|
| Rust, as written | 6 | 5 | 3 | 14 of 18 (all 18 compile) |
| Opoka, as written | 1 | 0 | 0 | 1 |
| Opoka, after `opc fix` | 4 | 0 | 0 | 4 |
| Opoka as it is after this round, as written | 5 | 0 | 0 | 5 |
| the same, after `opc fix` | 5 | 1 | 0 | 6 |

So on first contact, Rust is far ahead for agents that know it. The last two rows judge the same answers after the changes below. They
do not show how new programs would do, because the changes were made with these answers in view.

After `opc fix`, 6 of the 18 programs still do not compile: a `Copy` bound for `String`, comparisons that return -1 and 1, a view of a map's keys while the map
changes, methods of `String` on a type parameter, functions that do not exist, and a program that is not finished. 6 compile and are wrong, each through its own logic.

### The second answers

Each chat got its compiler's messages, or an input with a wrong result, once more (`round4/repair`, `round4/repaired`). The first of these messages did not say which
language they were about, and those for Opoka were pasted into the Rust chats of GPT and Gemini. Those answers do not count (`*-chat-in-rust.txt`). They
were sent again with a first line that names the language, and `judge.py` writes that line now. Right after two answers, of 6 each:

| | GPT | Gemini | DeepSeek | together |
|---|---|---|---|---|
| Rust | 6 | 5 | 3 | 14 of 18 |
| Opoka, with `opc fix` | 6 | 2 | 0 | 8 |
| the same, with the compiler after this round | 6 | 2 | 0 | 8 |

- **GPT** has all six programs right in both languages.
- **Gemini**: with the new compiler, all six of its programs compile. Four are wrong through their own logic: `trim()` where a space counts, a syntax error that is only found
  while evaluating, a schedule that is printed before the error, and `n + 1` that overflows. In Rust it made the last mistake too.
- **DeepSeek** repaired none of its programs, in Opoka (0 of 6) or in Rust (3 tried, the same wrong results).

What separates the languages after two answers is Gemini and DeepSeek, and what is left of it for Gemini is no longer the language's rules.

### What became of the mistakes

- `label` and `never` as names: allowed (TD-152).
- `x => n = y,`, a missing last comma, `catch _ => { .. }`, `x as usize`: allowed as short forms (TD-153).
- `u64 << u32`, by all three: allowed (TD-154).
- `io.println(name)` for an `&String`: allowed (TD-155).
- `sort_by_key` with a closure whose result borrows: allowed (TD-156).
- Missing captures, `@derive`, bounds, `clone`, fields by position, hidden variables: certain fixes (TD-157).
- `Box` had no `Clone`, so no tree of boxes could be copied. This was a gap in the library.
- Missing effects: still an error with a fix (TD-158).

The task of the editor did not say whether a command that changes nothing can be undone. Three readings count as right.

## Round 5: new tasks, and a fourth agent

Prepared 2026-12-27; no answers yet. This is no evidence for E2 either. The rules are those of round 4: the same six tasks (`round5/tasks.txt`) in Opoka
with the guide and in Rust without one, each in a new chat, then one more message with the compiler's errors. The tasks are new, because the language was changed after the answers
of round 4: shared bills, groups that can be taken apart again, patterns, a sheet with formulas, a row of steps on lines, and the changes between two texts. `round5/judge.py`
compares with short programs in Python on 43 to 59 inputs each.

A fresh Claude without memory joins DeepSeek, GPT and Gemini. Opoka was made by a Claude, so what this agent finds natural may be what the author found
natural. Its results stand in a column of their own, and are not in the sums that are compared with round 4.

Before sending, the author solved all tasks in both languages. The first drafts in Rust were all right at once, 6 of 6. In Opoka, 2 of 6 were, and 4 after `opc fix`. The other two:
`io.println(c ? "a" : "b")`, which is right now (TD-178), and a variant with both named and unnamed fields. The certain fixes were for the names of fields in patterns, and a borrow
of a borrow.

## Found while writing the prompts

I made these mistakes myself, and the messages were not good enough. All are repaired and tested
(`opoka-protocol/tests/fixes.txt`):

- `fn [] () { .. }`, a closure with an empty list, was refused without a hint.
- `for i in 0..3 { .. v[i] .. }` counts with `i64`. The compiler offered to convert `i`, and now offers `0_usize..3`.
- `sum += v`, where `sum` is a `&mut u32`, gave three messages, and **`opc fix` made it worse**: it wrote `sum += &mut v`
  and called that certain. Now it says once that `*` is missing.
- A closure that did not list what it uses gave one message for each use. Now it is one, with the whole list as a fix.
- A type parameter without `ref` that was given a closure that borrows got the advice to "own the data". Now it says that
  `ref F` takes such closures.

## Round 5: four agents, the same programs in Opoka and in Rust

Done 2026-12-27. This is no evidence for E2 either: free chats, by hand, once. Six new tasks (`round5/tasks.txt`): shared bills, groups that are joined with undo, a matcher of
patterns, a small spreadsheet, a line of steps over texts, and the differences between two texts. The rules are those of round 4: two new chats for each agent, one prompt each, no
search and no running of code. `round5/judge.py` has 43 to 59 inputs for each task.

New is a fourth agent, a fresh account of Claude without any memory of this project. Opoka was designed by a Claude, and it may be written the way that a Claude expects, so its results
have a column of their own and are not in the sums that are compared with round 4. The user did not say which model it was. DeepSeek did not write the lines `//// 1 bills`
between its programs in Opoka; they were added by hand, and nothing else was changed.

Right, of 6 each (`round5/replies`):

| | GPT | Gemini | DeepSeek | the three together | Claude |
|---|---|---|---|---|---|
| Rust, as written | 6 | 2 | 0 | 8 of 18 | 5 |
| Opoka, as written | 1 | 3 | 0 | 4 | 5 |
| Opoka, after `opc fix` | 3 | 4 | 0 | 7 | 5 |
| Opoka as it is after this round, as written | 1 | 4 | 0 | 5 | 5 |
| the same, after `opc fix` | 3 | 6 | 0 | 9 | 5 |

In round 4 the three had 14 of 18 in Rust, and 1 and 4 in Opoka. The tasks are other ones, and they were harder for all in Rust, so only the distance between the two languages says something:
it was 10 programs after `opc fix`, and it is 1 now. As before, the last two rows judge answers that the changes were made for, and say nothing about new programs. No second
message was sent this time: what is left is almost only the agents' own logic.

What was wrong, by its reason:

- **GPT**: three programs called variants with named fields without the names, `Op.literal(c, end)`. `opc fix` repairs every place, and the programs that remain wrong are so by their logic: `[9-a]` refused
  where the task allows it, the cell `A01` taken for `A1`, and a line with several spaces cut into empty words. In Rust it read all three as they were meant.
- **Gemini**: a `match` as the arm of another one, and a closure that makes a `String` for a bound `F: Fn(str) -> T`, which let it only trap. Both are the language's fault and are changed (TD-182).
  With that, all six are right. In Rust it had four wrong: after `undo` a group kept its members, `a**` was accepted, a reader of a circle was called a circle, and the same several spaces.
- **DeepSeek**: borrows moved out of, `matches!` 9 times, variables without a value, numbers of another size, missing effects. Its matcher of patterns has no right idea in either language. In Rust, one program does not compile and
  five are wrong; one of them prints the word `AMOUNT` instead of the amount.
- **Claude**: all six compile at once. The one that is wrong takes `upper ` with a space behind it for a step, in both languages.

Three of the four needed "is this value of that kind?" and had no short way to say it: GPT and Gemini wrote a function for it, and DeepSeek the macro of Rust. The compiler of Opoka itself, in Rust, has it 646 times. So there
is `x is Op.keep(_)` now. What the author had expected to matter did not come up: no answer had a block with a value in the arm of a `match`, or a closure without types.
Length: the programs in Opoka have between 1.02 (Gemini) and 1.34 times the characters of the same agent's in Rust.
