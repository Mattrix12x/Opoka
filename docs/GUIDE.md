# Opoka in a few pages

For everyone who writes Opoka for the first time, above all for AI agents: this is enough to write correct programs.
`opc guide` prints it, and the method `guide` of the protocol returns it. The specification has every detail, and
`opc explain CODE` shows the rule behind a message of the compiler.

Opoka compiles to machine code, has no garbage collector, and checks ownership like Rust: every value has one owner,
values that are not `Copy` move, and there are either many readers `&x` or one writer `&mut x`.

## 1. A program with most of what you need

```opoka
use std.io;

/// Copy types are copied when they are used. All others move, as in Rust.
@derive(Copy, Clone, PartialEq, Format)
struct Point {
    x: i32,
    y: i32,
}

enum Shape {
    dot,
    circle(f64),
    rectangle(width: f64, height: f64),
}

@derive(PartialEq, Format)
enum ParseError {
    empty,
    bad_digit(at: usize),
}

trait Area {
    fn area(&self) -> f64;
}

impl Area for Shape {
    fn area(&self) -> f64 {
        match self {
            Shape.dot => {
                return 0.0;
            }
            Shape.circle(r) => {
                return 3.0 * *r * *r;
            }
            Shape.rectangle(width, height) => {
                return *width * *height;
            }
        }
    }
}

/// A function that can fail says with what. It does not return a `Result`.
fn parse(text: str) fails ParseError -> u32 {
    if text.is_empty() {
        fail ParseError.empty;
    }
    var value: u32 = 0;
    for (i, c) in text.chars().enumerate() {
        let digit: u32 = c.to_digit(10) orelse fail ParseError.bad_digit(at: i);
        value = value * 10 + digit;
    }
    return value;
}

/// `try` hands a failure on to the caller.
fn sum(a: str, b: str) fails ParseError -> u32 {
    let first: u32 = try parse(a);
    return first + try parse(b);
}

/// A result that borrows says from which parameter: `in values`.
fn largest[T: Ord](values: Span[T]) -> Option[&T] in values {
    var best: usize = 0;
    for i in 0..values.len() {
        if values[i] > values[best] {
            best = i;
        }
    }
    return values.get(best);
}

struct Queue {
    items: Vec[u32],
    name: String,
}

impl Queue {
    /// `alloc` stands for getting memory. `new` has it because of `String.from`.
    fn new(name: str) effects [alloc, trap] -> Queue {
        return Queue(items: Vec.new(), name: String.from(name));
    }

    fn add(&mut self, text: str) effects [alloc, trap] -> bool {
        let n: u32 = parse(text) catch _ => return false;
        self.items.push(n);
        return true;
    }

    /// Without a clause, a function may only trap.
    fn total(&self) -> u64 {
        var sum: u64 = 0;
        for n in &self.items {
            sum += u64.from(*n);
        }
        return sum;
    }
}

struct Node {
    value: i32,
    next: Option[Box[Node]],
}

fn length(list: &Option[Box[Node]]) -> usize {
    match list {
        Option.some(node) => {
            return 1 + length(&node.next);
        }
        Option.none => {
            return 0;
        }
    }
}

fn main() effects [alloc, io, trap] {
    var q: Queue = Queue.new("numbers");
    for part in "12 7 x 30".split(' ') {
        if not q.add(part) {
            io.println(f"{part} is no number");
        }
    }
    let size: usize = q.items.len();
    let kind: static str = size > 2 and size < 10 ? "some" : "few or many";
    io.println(f"{q.name}: {kind}, together {q.total()}");
}

@test
fn everything_works() {
    let p: Point = Point(x: 1, y: 2);
    var moved: Point = p;
    moved.x += 5;
    assert(p.x == 1 and moved == Point(x: 6, y: 2));
    let shapes: [Shape; 2] = [Shape.circle(2.0), Shape.rectangle(width: 2.0, height: 1.5)];
    assert(shapes[0].area() == 12.0 and shapes[1].area() == 3.0);
    assert(
        Result.catching(fn () fails ParseError -> u32 {
            return try sum("40", "2");
        }) == Result.ok(42),
    );
    let numbers: [i32; 4] = [3, 9, -2, 9];
    assert(largest(numbers.span()) == Option.some(&9));
}
```

## 2. Rules, above all where Opoka is different from Rust, C and Python

1. `let` cannot be changed and `var` can. Write the type: `var n: u32 = 0;`. Only a tuple is taken apart without
   types: `let (a, b) = pair;`. A variable must not have the name of another variable that is still visible.
2. `if`, `for`, `while` and `loop` are statements without a value, and `break` and `continue` work in loops. To choose
   a value, write `condition ? a : b`. A function gives its result with `return`; a last line without `return` is an
   error. Statements end with `;`.
3. `and`, `or`, `not` instead of `&&`, `||`, `!`. Bit operators are `& | ^ ~ << >>`, and need parentheses next to
   anything else: `(a & 1) == 0`, `(x << 2) + 1`, `(a & b) ^ (~a & c)`.
4. There is no `::`, no `<T>` and no macro with `!`. Write `Vec.new()`, `Vec[u32]`, `fn f[T: Ord](x: T)`. A variant
   always has the name of its enum in front: `Option.some(x)`, `Option.none`, `Shape.dot`.
5. A struct is made by a call that names every field: `Point(x: 1, y: 2)`. There are no braces. Fields of a variant that have
   names are named as well: with `enum E { line(at: usize), text(str) }`, write `E.line(at: 3)` and `E.text("a")`.
6. The parts of a function come in this order, and what is not needed is left out:
   `fn name(x: T) fails Error effects [alloc, io, trap] -> Result in x`.
7. **Effects.** `alloc` gets memory (`push`, `String.from`, `Box.new`, `Vec.with_capacity`, ..., but not `Vec.new` and
   `String.new`), `io` prints and reads, `trap` can stop the program (arithmetic, an index, `assert`). A function lists
   the effects of everything that it calls. Without the clause it has `effects [trap]`. If you write the clause, `trap`
   has to be in it if it is needed. A closure needs no clause. What a closure may do is part of the bound that takes it:
   `fn all[F: Fn(str) effects [alloc, trap] -> String](f: F)`; without this clause it may only trap.
8. **Failures.** `fail e;` leaves with a failure. Each call that can fail is written `try f(x)`, which hands the failure
   on, or `f(x) catch e => value`, or `f(x) catch _ => return 0`, or `f(x) catch e { statements }`. Such a
   block has to leave with `return`, `fail`, `continue`, `break` or `trap`; only if the call has no result it may
   simply end. For an `Option`: `x orelse value`, `x orelse return 0`, `x orelse fail e`, `x orelse { statements }`. There is no `?` and no
   `unwrap`.
9. A function whose result is a borrow or a view (`&T`, `str`, `Span[T]`) says from which parameter: `-> str in text`,
   `-> &T in self`. Text that is written in the program, such as `""`, fits everywhere.
10. **Numbers** never change their type by themselves; see §3. All indexes and lengths are `usize`. A loop over plain
    numbers counts with `i64`, so write `0_usize..10` for indexes; `0..v.len()` already counts with `usize`.
11. Overflow, a division by zero and a wrong index stop the program. `a.checked_add(b)`, `checked_sub`, `checked_mul`,
    `checked_div` and `a.checked_neg()` give an `Option` instead. `a.wrapping_add(b)` wraps around, which hashes and
    checksums need for each `+` and `*`.
12. `str` is a view of text and `String` owns text; `s.as_str()` makes the view, and texts are compared as `str`,
    with `==` and also `<`, in the order of their bytes.
    `Span[T]` is a view of many values, from `v.span()` of a `Vec` or an array. `v[a..b]` is a part of a `Vec` or a
    `Span`, and of an array it is `v.span()[a..b]`. There is no `&[T]`. `for x in &v` gives an `&T`, so read it
    with `*x`; `for x in &mut v` gives an `&mut T`: `*x += 1`. `for x in v` takes the elements out of a `Vec`,
    which is gone then.
13. A `Vec` can hold texts and borrows: `Vec[str]`, `Vec[&T]`. It then borrows what they show, so it cannot outlive
    that, and a function that returns one says from what: `-> Vec[str] in text`. What you copy out of a list, as with
    `let w: str = words[0];`, does not depend on the list. A function that stores a borrow in something that it gets
    says so there: `fn note(log: &mut Vec[str] in line, line: str)`. To keep a text for longer, store
    `String.from(p)`.
    What shows only literals and other static data is a `static str`, a `static &T` or a `Vec[static str]`, and lasts as long
    as the program. It fits where `str`, `&T` or `&Vec[str]` is wanted, but not the other way round.
14. **`x is pattern`** asks whether a value matches, and gives a `bool`: `if t is E.line(_) {`, `c is 'a'..='z' | '0'..='9'`,
    `not (o is Option.none)`. It gives no names to the parts; `match` does.
    **`match`** needs an arm for every case; `_` is the rest. An arm is `pattern => { statements }` or
    `pattern => call(x),`, or a jump, an assignment or another `match`, such as `pattern => return x,`, `pattern => n = x,` and `pattern => match y { .. }`, with a guard `pattern if x > 3 => ...`. The parts
    of a variant have the names that its fields have: for `line(at: usize)`, write `E.line(at)` or `E.line(at: n)`. Patterns are also `1 | 2`, `'a'..='z'` and `MAX`, a
    constant. A `match` on something borrowed gives borrows of the parts: from `&` you read `*part`, and from `&mut`
    you can also write `*part = 3` or `part.field += 1`.
15. What is behind a borrow is changed with `*`: `*n += 1`. Fields and elements need none: `self.count += 1`,
    `v[i] = x`, `rows[r][c] = 0`.
16. A result that you do not want has to be thrown away on purpose: `let _ = f(x);`. Only what `insert`, `remove` and `pop`
    of a collection and `next` of an iterator give may be left alone. In the same way `let _ = x;` ends the value of a variable before the end of its
    block. There is no `drop(x)`.
17. `f"{name} {point.x} {f(y)}"` stands only directly in `io.println(..)`, `String.format(..)` or `text.write(..)`. A value
    can stand there too: `io.println("done")`, `io.println(n)`, `io.println(n > 1 ? "many" : "one")`. In the braces is any expression that has no braces itself: `{a + b}`,
    `{name orelse "?"}`. Numbers, `bool`, `char`, `str`, `String` and `Vec` can be
    printed, and own types with `@derive(Format)`. `{n:4}` fills up with spaces, `{n:04}` with zeros, `{n:x}` is
    hexadecimal, `{n:08x}` both, and `{x:.2}` has two digits behind the point.
18. `'x'` is a `char`, `"x"` a `str` and `b'x'` a `u8`. An index into a text counts bytes, and `text.as_bytes()[i]` is
    one: `b == b'('`, `u32.from(b - b'0')`, `out.push(char.from(b))`.
19. `Vec`, `String`, `Box`, `Option`, `Result`, `Span`, `SpanMut`, `assert`, `trap("why")` and the traits `Copy`,
    `Clone`, `PartialEq`, `Eq`, `PartialOrd`, `Ord`, `Hash`, `Format`, `Default`, `Drop` and `Iterator` are always there.
    Other things need a `use` line for each name, such as `use std.io;`, or their full name: `core.mem.swap(..)`.

## 3. From one number to another

| From | To | Write | Gives |
|---|---|---|---|
| `u32` | `u64`, `i64`, `usize`, `f64`: every value fits | `u64.from(x)` | the same number |
| `usize` | `u64` | `u64.from(x)` | the same number |
| any whole number | another one | `u32.truncate(x)` | the low bits |
| | | `u32.try_from(x)` | an `Option`, `none` if it does not fit |
| | | `u32.saturate(x)` | the nearest that fits |
| `u64`, `i64`, `usize` | `f64` | `f64.round_from(x)` | the nearest float |
| `f64` | whole number | `i64.saturate(x)` | without the part behind the point, the nearest that fits |
| `char` | `u32` | `u32.from(c)` | its number; `char.try_from(n)` gives an `Option` |

Where every value fits, `x as u64` means the same as `u64.from(x)`. Only the count of a shift may have another type:
`x << n`.

An average is `f64.round_from(sum) / f64.round_from(count)`: a division of whole numbers drops the rest.

## 4. A program with less common things

Iterators, results that borrow from several places, failures of other types, closures, trait objects, generic structs,
and changes through borrows.

```opoka
use alloc.map.HashMap;

const LIMIT: usize = 3;

/// A struct that holds a borrow or a view is a `ref struct`.
ref struct Lines {
    rest: str,
}

/// A loop can go over everything that is an `Iterator`.
impl Iterator for Lines {
    type Item = str;

    /// The line comes from the text that `self` looks at, and not from `self`: `in *self`. So it can still be
    /// used after the next call.
    fn next(&mut self) -> Option[str] in *self {
        if self.rest.is_empty() {
            return Option.none;
        }
        let all: str = self.rest;
        let end: usize = all.find(";") orelse all.len();
        self.rest = end < all.len() ? all[end + 1..all.len()] : "";
        return Option.some(all[0..end]);
    }
}

/// With several sources, a result can borrow from each of them.
fn longer(a: str, b: str) -> str in [a, b] {
    return a.len() >= b.len() ? a : b;
}

enum LoadError {
    line(at: usize, why: NumberError),
    too_many,
}

enum NumberError {
    not_a_digit(char),
}

fn number(text: str) fails NumberError -> u32 {
    var n: u32 = 0;
    for c in text.chars() {
        n = n * 10 + (c.to_digit(10) orelse fail NumberError.not_a_digit(c));
    }
    return n;
}

/// A failure of another type is turned into the own one with `catch`.
fn load(text: str) fails LoadError effects [alloc, trap] -> Vec[u32] {
    var all: Vec[u32] = Vec.new();
    for (i, line) in Lines(rest: text).enumerate() {
        if i == LIMIT {
            fail LoadError.too_many;
        }
        all.push(number(line.trim()) catch e => fail LoadError.line(at: i, why: e));
    }
    return all;
}

/// `F` is any closure, also one that borrows, and `E` stands for its effects. They are effects of `each` too, and of
/// every function that gets a closure to hand it on. It is called like a function, also behind a borrow.
fn each[F: FnMut(u32) effects [E], effect E](values: Span[u32], f: &mut F) effects [trap, E] {
    for v in values {
        f(*v);
    }
}

/// A closure lists what it uses from outside: `x` moves or copies it, `&x` and `&mut x` borrow it. Inside, a borrowed
/// one is a borrow, `*sum`, also if it was one outside, like `most`. Without anything from outside: `fn (v: u32) { .. }`.
fn sum_above(values: Span[u32], least: u32, most: &mut u32) -> u32 {
    var sum: u32 = 0;
    each(values, &mut fn [least, &mut sum, &mut most] (v: u32) {
        if v > least {
            *sum += v;
            *most = most.max(v);
        }
    });
    return sum;
}

/// A closure may fail too. `T` and `E` are what comes of it, whatever that is.
fn retry[T, E, F: FnMut(u32) fails E effects [X] -> T, effect X](
    times: u32,
    action: &mut F,
) fails E effects [trap, X] -> T {
    var i: u32 = 0;
    loop {
        i += 1;
        let value: T = action(i) catch e {
            if i < times {
                continue;
            }
            fail e;
        };
        return value;
    }
}

trait Animal {
    fn legs(&self) -> u32;

    /// A method can have a body that is used if an `impl` has none.
    fn is_bird(&self) -> bool {
        return self.legs() == 2;
    }
}

struct Dog {
    name: String,
}

struct Hen {
}

impl Animal for Dog {
    fn legs(&self) -> u32 {
        return self.name.is_empty() ? 0 : 4;
    }
}

impl Animal for Hen {
    fn legs(&self) -> u32 {
        return 2;
    }
}

/// Things of different types behind one trait.
fn count_legs(all: Span[Box[dyn Animal]]) -> u32 {
    var sum: u32 = 0;
    for a in all {
        sum += a.legs();
    }
    return sum;
}

trait Rule {
    fn holds(&self, n: u32) -> bool;
}

struct Check[F] {
    f: F,
}

impl[F: Fn(u32) -> bool] Rule for Check[F] {
    fn holds(&self, n: u32) -> bool {
        return self.f(n);
    }
}

/// A list of texts borrows what they show, here `text`.
fn long_words(text: str) effects [alloc, trap] -> Vec[str] in text {
    var words: Vec[str] = text.split(' ').filter(fn (word: &str) -> bool {
        return word.len() > 3;
    }).collect();
    words.sort();
    return words;
}

/// What keeps a closure takes `static F`: one that borrows nothing. It can still have copied or moved something.
fn add_rule[F: Fn(u32) -> bool](rules: &mut Vec[Box[dyn Rule]], f: static F) effects [alloc, trap] {
    rules.push(Box.new(Check(f: f)));
}

/// A generic struct. Its values may be ones that cannot be copied.
struct Pool[T] {
    free: Vec[T],
    used: usize,
}

impl[T] Pool[T] {
    fn take(&mut self) -> Option[T] {
        let value: T = self.free.pop() orelse return Option.none;
        self.used += 1;
        return Option.some(value);
    }

    fn first(&self) -> Option[&T] in self {
        return self.free.first();
    }
}

struct Entry {
    name: String,
    hits: u32,
}

/// `match` on `&mut` gives `&mut` to the parts, and `*part = ..` changes them. Fields are changed directly.
fn hit(place: &mut Option[Entry], name: str) effects [alloc, trap] -> u32 {
    match place {
        Option.some(e) => {
            if e.name.as_str() == name {
                e.hits += 1;
                return e.hits;
            }
        }
        Option.none => {
        }
    }
    *place = Option.some(Entry(name: String.from(name), hits: 1));
    return 1;
}

/// How often each word is there. A map keeps the order in which its keys were added, and sorting keeps the order of what is
/// equal.
fn frequent(text: str) effects [alloc, trap] -> Vec[(str, u32)] in text {
    var counts: HashMap[str, u32] = HashMap.new();
    for word in text.split_whitespace() {
        *counts.entry(word).or_insert(0) += 1;
    }
    var all: Vec[(str, u32)] = counts.into_iter().collect();
    all.sort_by_key(fn (e: &(str, u32)) -> i64 {
        return -i64.from(e.1);
    });
    return all;
}

/// The bits of a number, the lowest first. An array of one value is `[value; count]`.
fn bits(n: u8) -> [bool; 8] {
    var out: [bool; 8] = [false; 8];
    for i in 0_usize..8 {
        out[i] = ((n >> u8.truncate(i)) & 1) == 1;
    }
    return out;
}

@test
fn more_works() effects [alloc, trap] {
    let good: Vec[u32] = load("12; 7;30") catch _ => trap("this can be read");
    var most: u32 = 0;
    assert(sum_above(good.span(), 10, &mut most) == 42 and most == 30);
    let third: u32 = retry(5, &mut fn (i: u32) fails NumberError -> u32 {
        return i < 3 ? try number("x") : i;
    }) catch _ => 0;
    assert(third == 3);
    let _ = load("1;2x") catch e {
        match e {
            LoadError.line(at, why) => {
                assert(at == 1);
                match why {
                    NumberError.not_a_digit(c) => assert(c == 'x'),
                }
            }
            LoadError.too_many => trap("it has two lines"),
        }
        return;
    };
}

@test
fn even_more_works() effects [alloc, trap] {
    assert(longer("ab", "abc") == "abc");
    let words: Vec[str] = long_words("some of these are words");
    assert(words.len() == 3 and words[0] == "some" and words[2] == "words");
    var farm: Vec[Box[dyn Animal]] = Vec.new();
    farm.push(Box.new(Dog(name: String.from("Rex"))));
    farm.push(Box.new(Hen()));
    let often: Vec[(str, u32)] = frequent("a b c b");
    assert(often[0] == ("b", 2) and often[1].0 == "a" and often.len() == 3);
    assert(count_legs(farm.span()) == 6 and farm[1].is_bird());
    var rules: Vec[Box[dyn Rule]] = Vec.new();
    let limit: u32 = 9;
    add_rule(&mut rules, fn [limit] (n: u32) -> bool {
        return n < limit;
    });
    assert(rules[0].holds(8) and not rules[0].holds(9));
    var pool: Pool[String] = Pool(free: Vec.new(), used: 0);
    pool.free.push(String.from("a"));
    assert(
        pool.first().is_some() and pool.take().is_some() and pool.take().is_none() and pool.used == 1,
    );
    var place: Option[Entry] = Option.none;
    assert(hit(&mut place, "x") == 1 and hit(&mut place, "x") == 2 and hit(&mut place, "y") == 1);
    assert(bits(5)[0] and not bits(5)[1] and bits(5)[2]);
}
```

## 5. What the library has

Names and meanings are those of Rust's library where both have the same thing. What a list or a text can do as a view, it
can do itself: `v.iter()`, `v.sort()`, `s.trim()`; only an argument needs `v.span()` or `s.as_str()`.

**Lists.** `Vec.new()`, `Vec.from([1, 2])` (also from a view, a `Vec` or an iterator), `Vec.filled(n, x)` for `n` times `x`,
`Vec.with_capacity(n)`

- `push(x) pop() insert(i, x) remove(i) swap_remove(i) extend(more) append(&mut other) truncate(n) resize(n, x) clear()
  retain(f) dedup() drain(a..b) split_off(i) len() is_empty()`, `v[i]`, `v[a..b]`
- of every list, array and span: `iter() get(i) get_range(a..b) first() last() contains(&x) starts_with(span) ends_with(span) split_at(i)
  chunks(n) windows(n) binary_search(&x) is_sorted() to_vec()`; and if it can be changed: `sort() sort_by(f) sort_by_key(f)
  reverse() swap(i, j) fill(x) iter_mut() get_mut(i) last_mut() rotate_left(n) copy_from(span) split_at_mut(i)`. Sorting
  keeps the order of equal elements. `f` of `sort_by` gives an `Ordering`, with `use core.cmp.Ordering;`:
  `v.sort_by(fn (a: &T, b: &T) -> Ordering { return b.n.cmp(&a.n).then(a.name.cmp(&b.name)); });`
- `for x in &v` gives an `&T`, `for x in &mut v` an `&mut T`, `for x in v` the elements themselves, and arrays do the same

**Iterators.** From `iter()`, `chars()`, a range such as `0_u32..n`, or `v.into_iter()`:

- `map(f) filter(f) filter_map(f) flat_map(f) enumerate() zip(other) chain(other) rev() take(n) skip(n) step_by(n)
  take_while(f) skip_while(f) map_while(f) scan(start, f) peekable() copied() cloned()` give other iterators
- `collect() sum() product() count() min() max() min_by_key(f) max_by_key(f) any(f) all(f) find(f) find_map(f) position(f)
  fold(start, f) reduce(f) partition(f) unzip() eq(other) for_each(f) last() nth(n)` give a value. `collect`, `sum` and
  `product` need a place that says the type: `let n: u32 = v.iter().sum();`, or `v.iter().sum[u32]()`. `collect` makes any
  of the collections here, a map from pairs, or a `String` of characters or texts.
- a function that takes any iterator: `fn f[ref I: Iterator, I.Item = u32](it: I) effects [trap, I]`. The `I` in its
  effects stands for what the iterator does.

**Maps and sets**, `use alloc.map.HashMap;` and `use alloc.map.HashSet;`. They keep the order in which keys were added.

- `HashMap.new()`, `HashMap.from([(k, v)])`, `insert(k, v) get(k) get_mut(k) contains_key(k) remove(k) len() keys()
  values() values_mut() iter() retain(f)`, `for (k, v) in &m`. `get` gives an `Option[&V]`. A key to look for is a `k` that
  can be copied, an `&k`, or a `str` if the keys are `String`. A type parameter that is a key needs
  `K: Hash + Eq`, and `Clone` if you copy it.
- `*m.entry(k).or_insert(0) += 1;`, `m.entry(k).or_default().push(x);`, `m.entry(k).or_insert_with(f)`
- `HashSet`: `insert(x) contains(x) remove(x) union(&b) intersection(&b) difference(&b) is_subset(&b)`
- `use alloc.btree.BTreeMap;` and `use alloc.btree.BTreeSet;` have the same in the order of the keys, and
  `first_key_value() last_key_value() pop_first() pop_last() range(a..b) range_from(a) range_to(b)`; a set has `first() last()`
- `use alloc.heap.BinaryHeap;` gives the largest value first: `push(x) pop() peek() into_sorted_vec()`. For the smallest
  first, `use core.cmp.Reverse;`: `h.push(Reverse(value: x))` and `(h.pop() orelse break).value`

**Texts.** `str` and `String` both have

- `len() is_empty() chars() char_indices() bytes() as_bytes() lines() split_whitespace() trim() trim_start() trim_end()
  to_ascii_uppercase() to_ascii_lowercase() repeat(n) get(a..b)`, `text[a..b]` by bytes
- `find(p) rfind(p) contains(p) starts_with(p) ends_with(p) split(p) splitn(n, p) split_once(p) rsplit_once(p)
  strip_prefix(p) strip_suffix(p) replace(p, "new")`, where `p` is a `str`, a `char` or a function of a `char`
- `let n: u32 = text.parse() catch _ => 0;` reads whole numbers, floats, `bool` and `char`; it fails with
  `core.num.ParseError`
- `String`: `String.new() String.from(text) String.format(f"..")`, `String.from_utf8(bytes)` for an `Option[String]`, `write(f"..") push(c)
  push_str(text) pop() insert(i, c) remove(i) truncate(n) clear() as_str() into_bytes()`; `parts.join(", ")` of a list of texts
- `char`: `to_digit(10) is_ascii_digit() is_ascii_alphabetic() is_ascii_alphanumeric() is_whitespace()
  to_ascii_uppercase() to_ascii_lowercase()`

**Files and the system**, with `use std.fs;` and so on. All that can fail does so with `std.io.Error`, whose `kind` is an
`ErrorKind` such as `ErrorKind.not_found`.

- `fs.read_to_string(path) fs.read(path) fs.write(path, text) fs.exists(path) fs.read_dir(path) fs.create_dir_all(path)
  fs.remove_file(path) fs.remove_dir_all(path) fs.rename(a, b) fs.copy(a, b) fs.metadata(path)`; `File.open(path)
  File.create(path) File.append(path)`, `file.write(f"..") file.write_all(text) file.read(span) file.close()`
- `alloc.path`: `path.join(a, b) path.file_name(p) path.parent(p) path.extension(p)`; `std.env`: `env.args() env.var(name)`
- `std.time`: `Instant.now()`, `start.elapsed().as_millis()`, `time.unix_time()`; `std.process`: `process.exit(1)`
- `std.io`: `io.print(f"..") io.println(f"..") io.eprintln(f"..") io.read_line() io.read_text() io.read_all()`. `read_line`
  gives an `Option[String]`: `let line: String = (io.read_line() catch _ => trap("no input")) orelse break;`. Each call asks the
  system once. For thousands of lines, `var out: BufWriter[Stdout] = BufWriter.new(io.stdout());`, `try out.write(f"{x}\n");` and
  `try out.flush();` at the end are many times faster, and so is `BufReader.new(io.stdin())` with `read_line()`

**Others**

- `Option`: `is_some() is_none() is_some_and(f) as_ref() as_mut() take() copied() map(f) and_then(f) filter(f) unwrap_or(x) unwrap_or_default()`
- numbers: `min(b) max(b) abs() pow(n)`, whole ones also `count_ones() leading_zeros() trailing_zeros()
  rotate_left(n) rotate_right(n)`, where `n` is a `u32`, floats `sqrt() floor() ceil() round() is_nan()`; `u32.MAX`, `i64.MIN`
- `fn sum[T: Number](v: Span[T]) -> T` works for all numbers, with `+ - * / %`, `T.ZERO` and `T.ONE`; `use core.num.Number;`
- `alloc.deque.VecDeque`, a queue: `new() push_back(x) push_front(x) pop_front() pop_back() front() back() get(i) len()
  iter()`, `d[i]`
- `alloc.rc.Rc`, one value with several owners: `Rc.new(x)`, `r.clone()`, `*r`. What changes in it is in a
  `core.cell.Cell`, `c.get()` and `c.set(x)`, or in a `core.cell.RefCell`: `c.borrow().len()`, `c.borrow_mut().push(x)`. A link
  back is an `alloc.rc.Weak`: `Rc.downgrade(&r)`, and `w.upgrade()` gives an `Option[Rc[T]]`.
- `Box`: `new(x)`, `*b` is what is in it, and `b.field` goes through it. A `&Box[T]` can be given where a `&T` is
  expected. `b.into_inner()` takes the value out, and only then its parts can be moved.
- `core.mem.replace(&mut place, new)` gives the old value, `core.mem.take(&mut place)` leaves the default there, and `core.mem.swap(&mut a, &mut b)` exchanges two

**Vectors**, `use core.simd.Simd;`: several numbers at once, for loops that have to be fast. `let a: Simd[f32, 8] = Simd.splat(2.0);`,
`Simd.from_array([..])`, `Simd[f32, 8].load(v[i..i + 8])`, `a.store(to)`, `a + b * c` for each pair of lanes, `a[i]`, `a.sum()`, `a.map(f)`.
`a == b` is one `bool`; `a.less(b)` gives a `Mask` with an answer for each lane: `m.choose(a, b)`, `m.any()`, `m.all()`, `m.count()`. A generic
function takes `T: core.simd.Lane`.

**More modules.** `opc guide library` lists all, and `opc guide PATH`, such as `opc guide core.date`, shows what a module has.

- floats, without a `use`: `exp() ln() log2() log10() powf(y) sin() cos() tan() atan2(x) hypot(y) cbrt()`, and `f64.PI`; whole
  numbers: `gcd(b) isqrt() ilog2() to_be_bytes()`, `u32.from_le_bytes(b)`
- `core.random.Random`: `Random.new(seed)`, `r.range(1..=6) r.unit() r.shuffle(list.span_mut()) r.choose(list.span())`
- JSON: `@derive(Encode, Decode)` on a type with `use alloc.codec.Decode;` and `use alloc.codec.Encode;`, then with `use json;`
  `json.to_string(&x)` and `let x: T = try json.from_str(text);`. A field can have `@encoded("other name")` or
  `@encoded(default)`. `json.Value` is for data of any form.
- `alloc.encoding`: `hex(bytes) from_hex(text) base64(bytes) from_base64(text)`; `parse.Scanner` reads a text by a grammar,
  `parse.args` a command line, and `parse.csv` a table; `core.date`: `Date` and `DateTime`
- `std.log`: `log.info(f"..") log.warn(f"..") log.with("user", &id).error(f"..")`
- `std.net`: `TcpStream.connect("host:80") TcpListener.bind("127.0.0.1:0") UdpSocket.bind(address)`; with `use std.io.Read;`
  and `use std.io.Write;` a file and a connection have the same methods, also behind `BufReader.new(x)` and `BufWriter.new(x)`; a
  `BufWriter` loses what it still holds unless you call `flush()` at the end
- `compress.gzip`, `compress.zlib`: `compress(bytes, 6) decompress(bytes)`; `crypto.sha2`: `sha256(bytes)`; `unicode`: letters of
  all scripts, and `graphemes(text)`
- `std.test`: `test.for_all(500, make, holds)` tries random inputs, and shows the smallest for which `holds` says `false`.
  An `assert(a == b)` that fails shows both values in `opc test`.

## 6. Working with the compiler

```sh
opc new NAME         # a package: `opoka.toml` and `src/main.op`; in it, no command needs a file
opc check FILE       # every problem at once, with hints and fixes
opc fix FILE         # applies the fixes that are certain
opc lint FILE        # what is allowed and most likely not meant
opc run FILE         # runs `main`
opc test FILE        # runs the functions with `@test`
opc explain MEM-12   # the rule behind a message
```

In a package, `src/orders.op` is the module `NAME.orders`, and another module writes `use NAME.orders.Order;`. `opc add OTHER --path
../other` or `--git URL` uses another package. `opc guide tools` says more about packages, tests, measurements (`@bench`) and
documentation.

`opc guide threads` says how to use threads, locks, channels and tasks that wait (`await`). `opc guide c` says how to use a
library in C, C++ or Rust and how to be one, and `opc guide targets` how to make programs for other machines.
