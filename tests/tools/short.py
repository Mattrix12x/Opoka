#!/usr/bin/env python3
"""Asks Opoka and Rust about thousands of very short functions, and compares which ones they accept.

    short.py arguments [--length N] [--most N]    calls, methods and tuples with all combinations of N arguments
    short.py statements                           every kind of statement with every kind of value
    short.py sequences [--length N] [--most N]    N statements about exclusive borrows inside of structs
    short.py stores                               every way to put a borrow into something that lives longer
    short.py choices [--length N] [--most N]      N statements about borrows in options, enums, lists and closures, and about trees

What Rust alone refuses may be a hole in the rules, and what Opoka alone refuses is a program that agents will write and that is
right. Differences that are meant are left out: `MEANT` says why. The exit code is 1 if others are left. `borrows.py` makes longer
functions at random; here nothing is left out, which is how the two mistakes of TD-179 were found.
"""
import argparse
import itertools
import json
import os
import random
import re
import subprocess
import sys
import tempfile

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../..")

# Who refuses it, what the text of the function has in it, what the message has in it, and why this is so.
MEANT = [
    ("Rust", "", "as mutable more than once at a time", "the receiver and what is passed on are lent after the arguments (MEM-16)"),
    ("Rust", "", "use of moved value: `s`", "reading numbers for a tuple comes before `s` goes into it, because it changes nothing"),
    ("Rust", "o.r = &mut c;", "", "nothing reads the borrow after `c` ends, and `H` has no `Drop`"),
    ("Opoka", "", "ERR-9", "a result that nobody uses has to be thrown away on purpose"),
    ("Opoka", "any(", "MEM-13", "a closure captures the whole `s`, because its list says so"),
    ("Opoka", "let mut f =", "MEM-13", "the same"),
    ("Opoka", "let i = move", "MEM-5", "the same: the whole `t` has gone into the closure"),
    ("Opoka", "once(g)", "MEM-5", "a closure is never `Copy`"),
    ("Opoka", "", "MEM-25", "what a closure gives does not borrow from what it has captured"),
    ("Opoka", "for_each(|e| *e = &c)", "MEM-24", "a closure does not store what it has captured in what it is given"),
    ("Opoka", "", "TYP-30", "a `Cell` holds no borrows"),
    ("Opoka", ".iter().copied()", "MEM-1", "what is copied out of a list of borrows depends on the list: too strict, and rare"),
    ("Opoka", "[1].iter().map(", "MEM-1", "the same"),
    ("Opoka", "", "MOD-8", "a name is not used again for another variable"),
    ("Rust", "=> { m = x; }", "m.l", "after `m = x`, `m.l` is another place, which Rust's checker does not see yet"),
    ("Opoka", "l.r = &mut s;", "MEM-24", "a store through a borrow of a variable that was a parameter: too strict, and rare"),
]

# The name of an argument, how it is written in both languages, and its types.
ARGUMENTS = [
("s.n","s.n","s.n","i64","i64"),("s.t.m","s.t.m","s.t.m","i64","i64"),("s","s","s","&mut S","&mut S"),
("&s.n","&s.n","&s.n","&i64","&i64"),("&mut s.n","&mut s.n","&mut s.n","&mut i64","&mut i64"),("&mut s.t","&mut s.t","&mut s.t","&mut T","&mut T"),
("&mut s.v","&mut s.v","&mut s.v","&mut Vec[i64]","&mut Vec<i64>"),("s.v.len","s.v.len()","s.v.len()","usize","usize"),("s.v[0]","s.v[0]","s.v[0]","i64","i64"),
("&s.v[0]","&s.v[0]","&s.v[0]","&i64","&i64"),("s.v.pop","s.v.pop()","s.v.pop()","Option[i64]","Option<i64>"),
("o.n","o.n","o.n","i64","i64"),("o","o","o","S","S"),("&mut o","&mut o","&mut o","&mut S","&mut S"),("&o","&o","&o","&S","&S"),("o.v","o.v","o.v","Vec[i64]","Vec<i64>"),
("v[0]","v[0]","v[0]","i64","i64"),("v","v","v","SpanMut[i64]","&mut [i64]"),("v[0..1]","v[0..1]","&mut v[0..1]","SpanMut[i64]","&mut [i64]"),("v.len","v.len()","v.len()","usize","usize"),
("one(s)","one(s)","one(s)","i64","i64"),("s.go()","s.go()","s.go()","i64","i64"),("s.n+1","s.n + 1","s.n + 1","i64","i64"),("b.n","b.n","b.n","i64","i64"),("b","b","b","Box[S]","Box<S>"),("&mut *b","&mut *b","&mut *b","&mut S","&mut S"),
("new","S(n: s.n, v: Vec.new(), t: s.t)","S { n: s.n, v: Vec::new(), t: s.t }","S","S"),("cond","(s.n > 1 ? s.n : 2)","(if s.n > 1 { s.n } else { 2 })","i64","i64"),
("opt","Option.some(&mut *s)","Some(&mut *s)","Option[&mut S]","Option<&mut S>"),("tup","(s.n, 1_i64)","(s.n, 1_i64)","(i64, i64)","(i64, i64)"),("iter","s.v.iter().count()","s.v.iter().count()","usize","usize"),
("last","s.v.last_mut()","s.v.last_mut()","Option[&mut i64]","Option<&mut i64>"),("first","s.v.first()","s.v.first()","Option[&i64]","Option<&i64>"),("clo","s.v.iter().any(fn [&s] (x: &i64) -> bool { return *x == s.n; })","s.v.iter().any(|x| *x == s.n)","bool","bool"),
("move o","take(o)","take(o)","i64","i64"),
]

ARGUMENTS_OP = """@derive(Copy, Clone)
struct T { m: i64, }
struct S { n: i64, v: Vec[i64], t: T, k: usize, m: [i64; 3], o: Option[i64], }
fn one(s: &mut S) -> i64 { s.n += 1; return s.n; }
fn take(s: S) -> i64 { return s.n; }
fn same(a: &i64) -> i64 { return *a; }
fn both(v: Span[i64], i: usize) -> i64 { return v[i - 1]; }
impl S {
  fn go(&mut self) -> i64 { self.n += 1; return self.n; }
  fn get(&mut self) -> &mut i64 in self { return &mut self.n; }
  fn pick(&self, i: usize) -> i64 { return self.v[i]; }
  fn add(&mut self, i: i64) -> i64 { self.n += i; return self.n; }
  fn sum[F: Fn(i64) -> i64](&self, f: F) -> i64 { return f(self.n); }
"""
ARGUMENTS_RS = """#[derive(Copy, Clone)]
struct T { m: i64, }
struct S { n: i64, v: Vec<i64>, t: T, k: usize, m: [i64; 3], o: Option<i64>, }
fn one(s: &mut S) -> i64 { s.n += 1; return s.n; }
fn take(s: S) -> i64 { return s.n; }
fn same(a: &i64) -> i64 { return *a; }
fn both(v: &[i64], i: usize) -> i64 { return v[i - 1]; }
impl S {
  fn go(&mut self) -> i64 { self.n += 1; return self.n; }
  fn get(&mut self) -> &mut i64 { return &mut self.n; }
  fn pick(&self, i: usize) -> i64 { return self.v[i]; }
  fn add(&mut self, i: i64) -> i64 { self.n += i; return self.n; }
  fn sum<F: Fn(i64) -> i64>(&self, f: F) -> i64 { return f(self.n); }
"""
HEADS = (
    "fn {n}(s: &mut S, o_: S, v: SpanMut[i64], b_: Box[S], q: &mut i64) effects [alloc, trap] {{ var o: S = o_; var b: Box[S] = b_; {body} }}",
    "fn {n}(s: &mut S, o_: S, v: &mut [i64], b_: Box<S>, q: &mut i64) {{ let mut o = o_; let mut b = b_; {body} }}",
)


def some(all_, most):
    if len(all_) > most:
        random.Random(4).shuffle(all_)
    return all_[:most]


def arguments(length, most):
    """What stands before the functions, and the insides of the functions."""
    types = sorted({a[3:] for a in ARGUMENTS})
    kind = lambda a: str(types.index(a[3:]))
    combos = some(list(itertools.product(ARGUMENTS, repeat=length)), most)
    heads = [ARGUMENTS_OP, ARGUMENTS_RS]
    free = ["", ""]
    for c in sorted({tuple(kind(a) for a in c) for c in combos}):
        for i in (0, 1):
            list_ = ", ".join(f"p{j}: {types[int(t)][i]}" for j, t in enumerate(c))
            heads[i] += f"  fn m{'_'.join(c)}(&mut self, {list_}) {{ self.n += 1; }}\n"
            free[i] += f"fn f{'_'.join(c)}({list_}) {{ }}\n"
    bodies = []
    for c in combos:
        name = "_".join(kind(a) for a in c)
        parts = ", ".join(f"t{j}" for j in range(length))
        for form in ("f{0}({1});", "s.m{0}({1});", "let (" + parts + ") = ({1}); f{0}(" + parts + ");"):
            bodies.append(tuple(form.format(name, ", ".join(a[i] for a in c)) for i in (1, 2)))
    return [h + "}\n" + f for h, f in zip(heads, free)], HEADS, bodies


def statements(length, most):
    A = ARGUMENTS
    P=[("s.n",)*2,("s.v[0]",)*2,("s.v[s.k]",)*2,("s.v[one(s) as usize]","s.v[one(s) as usize]"),("v[0]",)*2,("v[s.k]",)*2,("*q",)*2,("o.n",)*2,("b.n",)*2,("s.t.m",)*2,("*s.get()",)*2,("*s.v.last_mut() orelse return","*s.v.last_mut().unwrap()"),("s.m[2]",)*2,("s.v[s.v.len() - 1]",)*2]
    P=[(a.replace("one(s) as usize","usize.truncate(one(s))"),b) for a,b in P if "orelse" not in a]
    X=[(a,b) for _,a,b,t,_ in A if t=="i64"]+[("q.max(1)","(*q).max(1)"),("s.pick(s.k)",)*2,("s.pick(s.v.len())",)*2,("s.add(s.n)",)*2,("s.v[s.k]",)*2,("s.m[1]",)*2,("same(&s.n)",)*2,("same(&s.v[s.k])",)*2,("s.add(s.pick(s.k))",)*2,("i64.truncate(s.v.len())","(s.v.len() as i64)"),("both(s.v.span(), s.v.len())","both(&s.v, s.v.len())"),("s.sum(fn (a: i64) -> i64 { return a; })","s.sum(|a| a)")]
    S=[]
    for a,b in P:
        for x,y in X:
            S+=[(f"{a} = {x};",f"{b} = {y};"),(f"{a} += {x};",f"{b} += {y};")]
    for x,y in X:
        S+=[(f"s.v.push({x});",f"s.v.push({y});"),(f"s.v.insert(s.k, {x});",f"s.v.insert(s.k, {y});"),(f"s.add({x});",f"s.add({y});"),(f"let z: &mut i64 = &mut s.v[0]; *z = 1; s.n = {x};",f"let z: &mut i64 = &mut s.v[0]; *z = 1; s.n = {y};"),
            (f"s.t = T(m: {x});",f"s.t = T {{ m: {y} }};"),(f"for i in 0_i64..{x} {{ s.n += i; }}",f"for i in 0_i64..{y} {{ s.n += i; }}"),(f"for i in &s.v {{ o.n += {x}; }}",f"for i in &s.v {{ o.n += {y}; }}"),
            (f"for i in &mut s.v {{ *i += {x}; }}",f"for i in &mut s.v {{ *i += {y}; }}"),(f"for i in 0..s.v.len() {{ s.v[i] += {x}; }}",f"for i in 0..s.v.len() {{ s.v[i] += {y}; }}"),
            (f"while s.n < {x} {{ s.n += 1; }}",f"while s.n < {y} {{ s.n += 1; }}"),(f"if {x} > s.n {{ s.n = {x}; }}",f"if {y} > s.n {{ s.n = {y}; }}"),
            (f"match s.v.get(0) {{ Option.some(e) => {{ o.n = *e + {x}; }} Option.none => {{ s.n = {x}; }} }}",f"match s.v.get(0) {{ Some(e) => {{ o.n = *e + {y}; }} None => {{ s.n = {y}; }} }}"),
            (f"match s.v.pop() {{ Option.some(e) => {{ s.n = e + {x}; }} Option.none => {{ s.v.push({x}); }} }}",f"match s.v.pop() {{ Some(e) => {{ s.n = e + {y}; }} None => {{ s.v.push({y}); }} }}"),
            (f"match &mut s.o {{ Option.some(e) => {{ *e += {x}; }} Option.none => {{ s.o = Option.some({x}); }} }}",f"match &mut s.o {{ Some(e) => {{ *e += {y}; }} None => {{ s.o = Some({y}); }} }}"),
            (f"let z: &i64 = s.v.first() orelse return; o.n = *z; s.n = {x};",f"let Some(z) = s.v.first() else {{ return }}; o.n = *z; s.n = {y};"),
            (f"let z: &i64 = s.v.first() orelse {{ s.n = {x}; return; }}; o.n = *z;",f"let Some(z) = s.v.first() else {{ s.n = {y}; return; }}; o.n = *z;"),
            (f"let r: &mut S = s; r.n = 1; s.n = {x};",f"let r: &mut S = s; r.n = 1; s.n = {y};"),(f"var r: &mut S = s; r = &mut o; r.n = 2;",f"let mut r: &mut S = s; r = &mut o; r.n = 2;"),
            (f"core.mem.swap(&mut s.n, &mut s.t.m); s.n = core.mem.replace(&mut s.t.m, {x});",f"std::mem::swap(&mut s.n, &mut s.t.m); s.n = std::mem::replace(&mut s.t.m, {y});")]
    return [ARGUMENTS_OP + "}\n", ARGUMENTS_RS + "}\n"], HEADS, some(list(dict.fromkeys(S)), most)


NESTED_OP = """struct S { n: i64, v: Vec[i64], }
ref struct H { r: &mut S, }
ref struct V { v: SpanMut[i64], }
fn change(s: &mut S) { s.n = 1; }
fn look(s: &S) { }
fn look_h(h: &H) { }
fn look_i(i: &i64) { }
fn fill(v: SpanMut[i64]) { v[0] = 1; }
fn hand(h: &mut H) -> &mut S in h { return h.r; }
fn see(h: &H) -> &S in h { return h.r; }
fn eat(h: H) { }
fn part(s: &mut S) -> SpanMut[i64] in s { return s.v.span_mut(); }
"""
NESTED_RS = """struct S { n: i64, v: Vec<i64>, }
struct H<'a> { r: &'a mut S, }
struct V<'a> { v: &'a mut [i64], }
fn change(s: &mut S) { s.n = 1; }
fn look(s: &S) { }
fn look_h(h: &H) { }
fn look_i(i: &i64) { }
fn fill(v: &mut [i64]) { v[0] = 1; }
fn hand<'x>(h: &'x mut H) -> &'x mut S { return h.r; }
fn see<'x>(h: &'x H) -> &'x S { return h.r; }
fn eat(h: H) { }
fn part(s: &mut S) -> &mut [i64] { return &mut s.v; }
"""
# For each statement the variable that it makes, the one that it needs, and how it is written in both languages; `None` if Rust writes it in the same way.
NESTED = [("", "", "change(h.r);",None),("a","","let a: &mut S = m.r;",None),("b","","let b: &S = m.r;",None),("p","","let p: &H = m;",None),("q","","let q: &H = &o;",None),
("","","change(o.r);",None),("","q","change(q.r);",None),("","","o.r.n = 1;",None),("","a","look(a);",None),("","a","change(a);",None),("","b","look(b);",None),("k","","let k: &mut H = m;",None),("","k","k.r.n = 1;",None),
("t","","let t: H = o;",None),("","t","change(t.r);",None),("","","m.r = &mut s;",None),("","","s.n = 1;",None),("e","","let e: &mut Vec[i64] = &mut m.r.v;","let e: &mut Vec<i64> = &mut m.r.v;"),("","e","e.push(1);",None),
("","p","look_h(p);",None),("","q","look_h(q);",None),("f","","let f: &i64 = &m.r.v[0];",None),("","f","look_i(f);",None),("","","m.r.v.push(2);",None),("g","","let g: &mut S = hand(m);",None),("","g","g.n = 2;",None),
("d","","let d: &S = see(h);",None),("","d","look(d);",None),("w","","let w: SpanMut[i64] = m.r.v.span_mut();","let w: &mut [i64] = &mut m.r.v;"),("","w","w[0] = 1;",None),("","w","fill(w);",None),("","","eat(o);",None),("","","fill(x.v);",None),("","","fill(y.v);",None),
("z","","let z: SpanMut[i64] = x.v;","let z: &mut [i64] = x.v;"),("z","","let z: SpanMut[i64] = y.v;","let z: &mut [i64] = y.v;"),("","z","z[0] = 2;",None),("","","x.v[0] = 3;",None),("","","y.v[0] = 3;",None),("j","","let j: H = H(r: m.r);","let j: H = H { r: m.r };"),("","j","change(j.r);",None),
("j","","let j: H = H(r: h.r);","let j: H = H { r: h.r };"),("i","","let i: SpanMut[i64] = part(m.r);","let i: &mut [i64] = part(m.r);"),("","i","i[0] = 2;",None),("","","change(&mut *h.r);",None),("","","look(h.r);",None),
("l","","let l = &mut o;",None),("","l","change(l.r);",None),("","l","l.r = &mut s;",None),("u","","let u = &m.r;",None),("","u","change(*u);",None),("","u","look(*u);",None),("a","u","let a: &mut S = *u;",None),
("","","{ var c: S = S(n: 1, v: Vec.new()); m.r = &mut c; }","{ let mut c = S { n: 1, v: Vec::new() }; m.r = &mut c; }"),("","","{ var c: S = S(n: 1, v: Vec.new()); o.r = &mut c; }","{ let mut c = S { n: 1, v: Vec::new() }; o.r = &mut c; }"),
("","","x.v.reverse();",None),("","","h.r.v.push(1);",None),("","","for g9 in y.v { *g9 = 1; }","for g9 in y.v.iter_mut() { *g9 = 1; }"),("","","for g9 in x.v { *g9 = 1; }","for g9 in x.v.iter_mut() { *g9 = 1; }"),
]


def bodies_of(all_, length, most):
    """Sequences of statements in which everything is made once, before it is used."""
    def fits(c):
        have = set()
        for made, needed, _, _ in c:
            if needed and needed not in have or made and made in have:
                return False
            have |= {made} - {""}
        # What is made is used, so that shorter ones do not come again.
        return all(not a[0] or any(b[1] == a[0] for b in c) for a in c)

    if len(all_) ** length < 5e6:
        found = some([c for c in itertools.product(all_, repeat=length) if fits(c)], most)
    else:
        r, found = random.Random(5), {}
        while len(found) < most:
            c = tuple(r.choice(all_) for _ in range(length))
            if fits(c):
                found[c] = True
    return [(" ".join(s[2] for s in c), " ".join(s[3] or s[2] for s in c)) for c in found]


def sequences(length, most):
    heads = (
        "fn {n}(h: &H, m: &mut H, o_: H, x: &V, y: &mut V) effects [alloc, trap] {{ var s: S = S(n: 1, v: Vec.new()); var o: H = o_; {body} }}",
        "fn {n}<'z>(h: &H<'z>, m: &mut H<'z>, o_: H<'z>, x: &V<'z>, y: &mut V<'z>) {{ let mut s: S = S {{ n: 1, v: Vec::new() }}; let mut o: H = o_; {body} }}",
    )
    return [NESTED_OP, NESTED_RS], heads, bodies_of(NESTED, length, most)


CHOICES_OP = """struct S { n: i64, v: Vec[i64], }
ref enum E { one(&mut S), two(&S, &mut i64), no, }
struct Tree { n: i64, l: Option[Box[Tree]], }
ref struct Turn[F] { f: F, }
fn change(s: &mut S) { s.n = 1; }
fn look(s: &S) { }
fn inside(o: &mut Option[&mut S]) -> Option[&mut S] in o { match o { Option.some(s) => return Option.some(&mut **s), Option.none => return Option.none, } }
fn call[ref F: FnMut()](f: &mut F) { f(); }
fn once[ref F: FnOnce()](f: F) { f(); }
"""
CHOICES_RS = """struct S { n: i64, v: Vec<i64>, }
enum E<'a> { one(&'a mut S), two(&'a S, &'a mut i64), no, }
struct Tree { n: i64, l: Option<Box<Tree>>, }
fn change(s: &mut S) { s.n = 1; }
fn look(s: &S) { }
fn inside<'x>(o: &'x mut Option<&mut S>) -> Option<&'x mut S> { match o { Some(s) => return Some(&mut **s), None => return None, } }
fn call<F: FnMut()>(f: &mut F) { f(); }
fn once<F: FnOnce()>(f: F) { f(); }
"""
CHOICES = [
    ("a", "", "let a: &mut S = &mut s;", "let a: &mut S = &mut s;"),
    ("", "a", "change(a);", "change(a);"),
    ("", "a", "look(a);", "look(a);"),
    ("b", "", "let b: &S = &s;", "let b: &S = &s;"),
    ("", "b", "look(b);", "look(b);"),
    ("", "", "s.n = 1;", "s.n = 1;"),
    ("", "", "look(&s);", "look(&s);"),
    ("o", "", "var o: Option[&mut S] = Option.some(&mut s);", "let mut o: Option<&mut S> = Some(&mut s);"),
    ("", "o", "match &mut o { Option.some(x) => { change(*x); } Option.none => { } }", "match &mut o { Some(x) => { change(*x); } None => { } }"),
    ("", "o", "match o { Option.some(x) => { change(x); } Option.none => { } }", "match o { Some(x) => { change(x); } None => { } }"),
    ("", "o", "match &o { Option.some(x) => { look(*x); } Option.none => { } }", "match &o { Some(x) => { look(*x); } None => { } }"),
    ("x", "o", "let x: &mut S = o.take() orelse return;", "let Some(x) = o.take() else { return };"),
    ("", "x", "change(x);", "change(x);"),
    ("y", "o", "let y: Option[&mut S] = inside(&mut o);", "let y: Option<&mut S> = inside(&mut o);"),
    ("", "y", "let _ = y.is_some();", "let _ = y.is_some();"),
    ("", "y", "match y { Option.some(q) => { q.n = 2; } Option.none => { } }", "match y { Some(q) => { q.n = 2; } None => { } }"),
    ("", "", "match p { Option.some(x) => { change(*x); } Option.none => { } }", "match p { Some(x) => { change(*x); } None => { } }"),
    ("", "", "match r { Option.some(x) => { change(*x); } Option.none => { } }", "match r { Some(x) => { change(*x); } None => { } }"),
    ("", "", "match r { Option.some(x) => { look(*x); } Option.none => { } }", "match r { Some(x) => { look(*x); } None => { } }"),
    ("z", "", "let z: Option[&mut S] = inside(p);", "let z: Option<&mut S> = inside(p);"),
    ("", "z", "match z { Option.some(q) => { q.n = 2; } Option.none => { } }", "match z { Some(q) => { q.n = 2; } None => { } }"),
    ("", "", "*p = Option.none;", "*p = None;"),
    ("", "", "*p = Option.some(&mut s);", "*p = Some(&mut s);"),
    ("", "", "*p = Option.some(w);", "*p = Some(w);"),
    ("", "", "change(w);", "change(w);"),
    ("e", "", "var e: E = E.one(&mut s);", "let mut e: E = E::one(&mut s);"),
    ("e", "", "var e: E = E.two(&t, &mut s.n);", "let mut e: E = E::two(&t, &mut s.n);"),
    ("", "e", "match &mut e { E.one(x) => { x.n = 1; } E.two(x, y) => { **y = x.n; } E.no => { } }", "match &mut e { E::one(x) => { x.n = 1; } E::two(x, y) => { **y = x.n; } E::no => { } }"),
    ("", "e", "match e { E.one(x) => { x.n = 1; } E.two(x, y) => { *y = x.n; } E.no => { } }", "match e { E::one(x) => { x.n = 1; } E::two(x, y) => { *y = x.n; } E::no => { } }"),
    ("", "e", "e = E.two(&s, &mut t.n);", "e = E::two(&s, &mut t.n);"),
    ("", "e", "e = E.no;", "e = E::no;"),
    ("", "", "t.n = 4;", "t.n = 4;"),
    ("", "", "look(&t);", "look(&t);"),
    ("f", "", "var f = fn [&mut s] () { s.n += 1; };", "let mut f = || { s.n += 1; };"),
    ("", "f", "f();", "f();"),
    ("", "f", "call(&mut f);", "call(&mut f);"),
    ("", "f", "once(f);", "once(f);"),
    ("g", "", "let g = fn [&s] () { look(s); };", "let g = || { look(&s); };"),
    ("", "g", "g();", "g();"),
    ("", "g", "once(g);", "once(g);"),
    ("h", "", "var h = fn [w] () { w.n = 3; };", "let mut h = move || { w.n = 3; };"),
    ("", "h", "h();", "h();"),
    ("", "h", "call(&mut h);", "call(&mut h);"),
    ("i", "", "let i = fn [t] () { let _ = t.v.len(); };", "let i = move || { let _ = t.v.len(); };"),
    ("", "i", "i();", "i();"),
    ("", "i", "once(i);", "once(i);"),
    ("c", "", "var c: Vec[&mut S] = Vec.new();", "let mut c: Vec<&mut S> = Vec::new();"),
    ("", "c", "c.push(&mut s);", "c.push(&mut s);"),
    ("", "c", "c.push(w);", "c.push(w);"),
    ("", "c", "for x in &mut c { change(*x); }", "for x in &mut c { change(*x); }"),
    ("", "c", "for x in c { change(x); }", "for x in c { change(x); }"),
    ("", "c", "let _ = c.len();", "let _ = c.len();"),
    ("", "c", "c.clear();", "c.clear();"),
    ("", "c", "change(c[0]);", "change(c[0]);"),
    ("", "c", "look(c[0]);", "look(c[0]);"),
    ("j", "c", "let j: &mut S = c.pop() orelse return;", "let Some(j) = c.pop() else { return };"),
    ("", "j", "j.n = 1;", "j.n = 1;"),
    ("k", "", "let k: &i64 = s.v.first() orelse return;", "let Some(k) = s.v.first() else { return };"),
    ("", "k", "let _ = *k;", "let _ = *k;"),
    ("", "", "s.v.push(1);", "s.v.push(1);"),
    ("l", "", "let l: &mut i64 = s.v.last_mut() orelse return;", "let Some(l) = s.v.last_mut() else { return };"),
    ("", "l", "*l = 2;", "*l = 2;"),
    ("d", "", "let d: (&mut i64, &mut Vec[i64]) = (&mut s.n, &mut s.v);", "let d: (&mut i64, &mut Vec<i64>) = (&mut s.n, &mut s.v);"),
    ("", "d", "*d.0 = 1;", "*d.0 = 1;"),
    ("", "d", "d.1.push(1);", "d.1.push(1);"),
    ("m", "", "var m: &mut Tree = u;", "let mut m: &mut Tree = u;"),
    ("", "m", "match &mut m.l { Option.some(x) => { m = x; } Option.none => { } }", "match &mut m.l { Some(x) => { m = x; } None => { } }"),
    ("", "m", "m.l = Option.none;", "m.l = None;"),
    ("", "m", "m.n = 2;", "m.n = 2;"),
    ("", "", "u.n = 1;", "u.n = 1;"),
    ("", "m", "while m.l.is_some() { match &mut m.l { Option.some(x) => { m = x; } Option.none => { return; } } }", "while m.l.is_some() { match &mut m.l { Some(x) => { m = x; } None => { return; } } }"),
    ("n", "", "let n: Option[Box[Tree]] = u.l.take();", "let n: Option<Box<Tree>> = u.l.take();"),
    ("", "n", "u.l = n;", "u.l = n;"),
    ("", "m", "u.l = Option.some(Box.new(Tree(n: 1, l: m.l.take())));", "u.l = Some(Box::new(Tree { n: 1, l: m.l.take() }));"),
]


def choices(length, most):
    heads = (
        "fn {n}(p: &mut Option[&mut S] in w, r: &Option[&mut S], w: &mut S, u: &mut Tree) effects [alloc, trap] {{ var s: S = S(n: 1, v: Vec.new()); var t: S = S(n: 1, v: Vec.new()); {body} }}",
        "fn {n}<'z>(p: &mut Option<&'z mut S>, r: &Option<&'z mut S>, w: &'z mut S, u: &mut Tree) {{ let mut s: S = S {{ n: 1, v: Vec::new() }}; let mut t: S = S {{ n: 1, v: Vec::new() }}; {body} }}",
    )
    return [CHOICES_OP, CHOICES_RS], heads, bodies_of(CHOICES, length, most)


STORES_OP = """use alloc.btree.BTreeMap;
use alloc.deque.VecDeque;
use alloc.heap.BinaryHeap;
use alloc.map.HashMap;
use alloc.map.HashSet;
use alloc.rc.Rc;
use core.cell.Cell;
use core.cell.RefCell;
ref struct H { r: &i64, }
ref struct G[ref T] { t: T, }
impl[ref T] G[T] {
    fn put(&mut self in t, t: T) { self.t = t; }
    fn both(&mut self in *o, o: &mut G[T] in *self) { core.mem.swap(&mut self.t, &mut o.t); }
}
ref enum E { one(&i64), no, }
fn look(x: &i64) { }
fn put[ref T](v: &mut Vec[T] in x, x: T) effects [alloc, trap] { v.push(x); }
fn set[ref T](v: &mut T in x, x: T) { *v = x; }
fn pick(a: &i64, b: &i64) -> &i64 in [a, b] { return *a > *b ? a : b; }
fn first(a: &i64, b: &i64) -> &i64 in a { return a; }
"""
STORES_RS = """use std::collections::*;
use std::rc::Rc;
use std::cell::{Cell, RefCell};
struct H<'a> { r: &'a i64, }
struct G<T> { t: T, }
impl<T> G<T> {
    fn put(&mut self, t: T) { self.t = t; }
    fn both(&mut self, o: &mut G<T>) { std::mem::swap(&mut self.t, &mut o.t); }
}
enum E<'a> { one(&'a i64), no, }
fn look(x: &i64) { }
fn put<T>(v: &mut Vec<T>, x: T) { v.push(x); }
fn set<T>(v: &mut T, x: T) { *v = x; }
fn pick<'x>(a: &'x i64, b: &'x i64) -> &'x i64 { return if *a > *b { a } else { b }; }
fn first<'x>(a: &'x i64, b: &i64) -> &'x i64 { return a; }
"""
# Something that holds the borrow `&z`, how it is made and used in both languages, and ways to put the borrow `X` into it.
STORES = [
    (
        "var v: Vec[&i64] = Vec.new(); v.push(&z);",
        "let mut v: Vec<&i64> = Vec::new(); v.push(&z);",
        "look(v[0]);",
        "look(v[0]);",
        [
            ("v.push(X);", "v.push(X);"),
            ("v.insert(0, X);", "v.insert(0, X);"),
            ("v[0] = X;", "v[0] = X;"),
            ("put(&mut v, X);", "put(&mut v, X);"),
            ("v.extend([X]);", "v.extend([X]);"),
            ("v.resize(3, X);", "v.resize(3, X);"),
            ("v.fill(X);", "v.fill(X);"),
            ("*(v.last_mut() orelse return) = X;", "*v.last_mut().unwrap() = X;"),
            ("for e in &mut v { *e = X; }", "for e in &mut v { *e = X; }"),
            ("for e in v.iter_mut() { *e = X; }", "for e in v.iter_mut() { *e = X; }"),
            ("v.iter_mut().for_each(fn [&c] (e: &mut &i64) { *e = c; });", "v.iter_mut().for_each(|e| *e = &c);"),
            ("v = Vec.from([X]);", "v = Vec::from([X]);"),
            ("var w: Vec[&i64] = Vec.new(); w.push(X); core.mem.swap(&mut v, &mut w);", "let mut w: Vec<&i64> = Vec::new(); w.push(X); std::mem::swap(&mut v, &mut w);"),
            ("var w: Vec[&i64] = Vec.new(); w.push(X); v.append(&mut w);", "let mut w: Vec<&i64> = Vec::new(); w.push(X); v.append(&mut w);"),
            ("var w: Vec[&i64] = Vec.new(); w.push(X); v = w;", "let mut w: Vec<&i64> = Vec::new(); w.push(X); v = w;"),
            ("var w: Vec[&i64] = Vec.new(); w.push(X); v[0] = w[0];", "let mut w: Vec<&i64> = Vec::new(); w.push(X); v[0] = w[0];"),
            ("var w: Vec[&i64] = Vec.new(); w.push(X); v.extend(w);", "let mut w: Vec<&i64> = Vec::new(); w.push(X); v.extend(w);"),
            ("var w: Vec[&i64] = Vec.new(); w.push(X); v.copy_from(w.span());", "let mut w: Vec<&i64> = Vec::new(); w.push(X); v.copy_from_slice(&w);"),
            ("var w: [&i64; 1] = [X]; core.mem.swap(&mut v[0], &mut w[0]);", "let mut w: [&i64; 1] = [X]; std::mem::swap(&mut v[0], &mut w[0]);"),
            ("let _ = core.mem.replace(&mut v[0], X);", "let _ = std::mem::replace(&mut v[0], X);"),
            ("let (l, r) = v.split_at_mut(0); r[0] = X;", "let (l, r) = v.split_at_mut(0); r[0] = X;"),
            ("let l: &mut Vec[&i64] = &mut v; l.push(X);", "let l: &mut Vec<&i64> = &mut v; l.push(X);"),
            ("let l: SpanMut[&i64] = v.span_mut(); l[0] = X;", "let l: &mut [&i64] = &mut v; l[0] = X;"),
            ("v.retain(fn [&c] (e: & &i64) -> bool { return **e > *c; });", "v.retain(|e| **e > c);"),
            ("v = [1].iter().map(fn [&c] (e: &i64) -> &i64 { return c; }).collect();", "v = [1].iter().map(|e| &c).collect();"),
            ("v.push(pick(&z, X));", "v.push(pick(&z, X));"),
            ("v.push(first(&z, X));", "v.push(first(&z, X));"),
            ("v.push(first(X, &z));", "v.push(first(X, &z));"),
        ],
    ),
    (
        "var m: HashMap[i64, &i64] = HashMap.new(); m.insert(1, &z);",
        "let mut m: HashMap<i64, &i64> = HashMap::new(); m.insert(1, &z);",
        "look(*(m.get(1) orelse return));",
        "look(m.get(&1).unwrap());",
        [
            ("m.insert(1, X);", "m.insert(1, X);"),
            ("*m.entry(1).or_insert(&z) = X;", "*m.entry(1).or_insert(&z) = X;"),
            ("let _ = m.entry(2).or_insert(X);", "let _ = m.entry(2).or_insert(X);"),
            ("let _ = m.entry(2).or_insert_with(fn [&c] () -> &i64 { return c; });", "let _ = m.entry(2).or_insert_with(|| &c);"),
            ("*(m.get_mut(1) orelse return) = X;", "*m.get_mut(&1).unwrap() = X;"),
            ("for e in m.values_mut() { *e = X; }", "for e in m.values_mut() { *e = X; }"),
            ("m = HashMap.from([(1, X)]);", "m = HashMap::from([(1, X)]);"),
            ("for (_, e) in &mut m { *e = X; }", "for (_, e) in &mut m { *e = X; }"),
        ],
    ),
    (
        "var k: HashMap[&i64, i64] = HashMap.new(); k.insert(&z, 1);",
        "let mut k: HashMap<&i64, i64> = HashMap::new(); k.insert(&z, 1);",
        "for e in k.keys() { look(*e); }",
        "for e in k.keys() { look(*e); }",
        [
            ("k.insert(X, 1);", "k.insert(X, 1);"),
            ("*k.entry(X).or_insert(0) += 1;", "*k.entry(X).or_insert(0) += 1;"),
            ("let _ = k.get(X);", "let _ = k.get(X);"),
            ("let _ = k.contains_key(X);", "let _ = k.contains_key(X);"),
            ("k.remove(X);", "k.remove(X);"),
        ],
    ),
    (
        "var s: HashSet[&i64] = HashSet.new(); s.insert(&z);",
        "let mut s: HashSet<&i64> = HashSet::new(); s.insert(&z);",
        "for e in &s { look(*e); }",
        "for e in &s { look(*e); }",
        [
            ("s.insert(X);", "s.insert(X);"),
            ("let _ = s.contains(X);", "let _ = s.contains(X);"),
            ("s = [X].iter().copied().collect();", "s = [X].iter().copied().collect();"),
        ],
    ),
    (
        "var t: BTreeMap[i64, &i64] = BTreeMap.new(); t.insert(1, &z);",
        "let mut t: BTreeMap<i64, &i64> = BTreeMap::new(); t.insert(1, &z);",
        "look(*(t.get(1) orelse return));",
        "look(t.get(&1).unwrap());",
        [
            ("t.insert(1, X);", "t.insert(1, X);"),
            ("*t.entry(1).or_insert(&z) = X;", "*t.entry(1).or_insert(&z) = X;"),
            ("*(t.get_mut(1) orelse return) = X;", "*t.get_mut(&1).unwrap() = X;"),
        ],
    ),
    (
        "var d: VecDeque[&i64] = VecDeque.new(); d.push_back(&z);",
        "let mut d: VecDeque<&i64> = VecDeque::new(); d.push_back(&z);",
        "look(d[0]);",
        "look(d[0]);",
        [
            ("d.push_back(X);", "d.push_back(X);"),
            ("d.push_front(X);", "d.push_front(X);"),
            ("d[0] = X;", "d[0] = X;"),
        ],
    ),
    (
        "var h: BinaryHeap[&i64] = BinaryHeap.new(); h.push(&z);",
        "let mut h: BinaryHeap<&i64> = BinaryHeap::new(); h.push(&z);",
        "look(*(h.peek() orelse return));",
        "look(h.peek().unwrap());",
        [
            ("h.push(X);", "h.push(X);"),
        ],
    ),
    (
        "var o: Option[&i64] = Option.some(&z);",
        "let mut o: Option<&i64> = Some(&z);",
        "look(o orelse return);",
        "look(o.unwrap());",
        [
            ("o = Option.some(X);", "o = Some(X);"),
            ("let _ = o.replace(X);", "let _ = o.replace(X);"),
            ("*(o.as_mut() orelse return) = X;", "*o.as_mut().unwrap() = X;"),
            ("match &mut o { Option.some(e) => { *e = X; } Option.none => { } }", "match &mut o { Some(e) => { *e = X; } None => { } }"),
            ("let w: i64 = *(o.unwrap_or(X));", "let w: i64 = *(o.unwrap_or(X));"),
            ("o = o.filter(fn [&c] (e: & &i64) -> bool { return **e > *c; });", "o = o.filter(|e| **e > c);"),
            ("o = o.map(fn [&c] (e: &i64) -> &i64 { return c; });", "o = o.map(|e| &c);"),
            ("o = o.and_then(fn [&c] (e: &i64) -> Option[&i64] { return Option.some(c); });", "o = o.and_then(|e| Some(&c));"),
            ("var w: Option[&i64] = Option.some(X); core.mem.swap(&mut o, &mut w);", "let mut w: Option<&i64> = Some(X); std::mem::swap(&mut o, &mut w);"),
            ("set(&mut o, Option.some(X));", "set(&mut o, Some(X));"),
        ],
    ),
    (
        "let e: Cell[&i64] = Cell.new(&z);",
        "let e: Cell<&i64> = Cell::new(&z);",
        "look(e.get());",
        "look(e.get());",
        [
            ("e.set(X);", "e.set(X);"),
            ("let _ = e.replace(X);", "let _ = e.replace(X);"),
            ("let w: Cell[&i64] = Cell.new(X); e.swap(&w);", "let w: Cell<&i64> = Cell::new(X); e.swap(&w);"),
        ],
    ),
    (
        "let f: RefCell[Vec[&i64]] = RefCell.new(Vec.new()); f.borrow_mut().push(&z);",
        "let f: RefCell<Vec<&i64>> = RefCell::new(Vec::new()); f.borrow_mut().push(&z);",
        "look(f.borrow()[0]);",
        "look(f.borrow()[0]);",
        [
            ("f.borrow_mut().push(X);", "f.borrow_mut().push(X);"),
            ("f.borrow_mut()[0] = X;", "f.borrow_mut()[0] = X;"),
            ("let l: &RefCell[Vec[&i64]] = &f; l.borrow_mut().push(X);", "let l: &RefCell<Vec<&i64>> = &f; l.borrow_mut().push(X);"),
        ],
    ),
    (
        "let r: Rc[Cell[&i64]] = Rc.new(Cell.new(&z));",
        "let r: Rc<Cell<&i64>> = Rc::new(Cell::new(&z));",
        "look(r.get());",
        "look(r.get());",
        [
            ("r.set(X);", "r.set(X);"),
            ("let w: Rc[Cell[&i64]] = r.clone(); w.set(X);", "let w: Rc<Cell<&i64>> = r.clone(); w.set(X);"),
        ],
    ),
    (
        "var g: G[&i64] = G(t: &z);",
        "let mut g: G<&i64> = G { t: &z };",
        "look(g.t);",
        "look(g.t);",
        [
            ("g.put(X);", "g.put(X);"),
            ("g.t = X;", "g.t = X;"),
            ("var w: G[&i64] = G(t: X); g.both(&mut w);", "let mut w: G<&i64> = G { t: X }; g.both(&mut w);"),
            ("var w: G[&i64] = G(t: X); w.both(&mut g);", "let mut w: G<&i64> = G { t: X }; w.both(&mut g);"),
            ("set(&mut g.t, X);", "set(&mut g.t, X);"),
            ("let l: &mut G[&i64] = &mut g; l.put(X);", "let l: &mut G<&i64> = &mut g; l.put(X);"),
        ],
    ),
    (
        "var q: H = H(r: &z);",
        "let mut q: H = H { r: &z };",
        "look(q.r);",
        "look(q.r);",
        [
            ("q.r = X;", "q.r = X;"),
            ("q = H(r: X);", "q = H { r: X };"),
            ("let l: &mut H = &mut q; l.r = X;", "let l: &mut H = &mut q; l.r = X;"),
            ("let l: &mut &i64 = &mut q.r; *l = X;", "let l: &mut &i64 = &mut q.r; *l = X;"),
        ],
    ),
    (
        "var a: (i64, &i64) = (1, &z);",
        "let mut a: (i64, &i64) = (1, &z);",
        "look(a.1);",
        "look(a.1);",
        [
            ("a.1 = X;", "a.1 = X;"),
            ("a = (2, X);", "a = (2, X);"),
        ],
    ),
    (
        "var b: Box[&i64] = Box.new(&z);",
        "let mut b: Box<&i64> = Box::new(&z);",
        "look(*b);",
        "look(*b);",
        [
            ("*b = X;", "*b = X;"),
            ("b = Box.new(X);", "b = Box::new(X);"),
        ],
    ),
    (
        "var i: E = E.one(&z);",
        "let mut i: E = E::one(&z);",
        "match i { E.one(e) => { look(e); } E.no => { } }",
        "match i { E::one(e) => { look(e); } E::no => { } }",
        [
            ("i = E.one(X);", "i = E::one(X);"),
            ("match &mut i { E.one(e) => { *e = X; } E.no => { } }", "match &mut i { E::one(e) => { *e = X; } E::no => { } }"),
        ],
    ),
    (
        "var x: &i64 = &z;",
        "let mut x: &i64 = &z;",
        "look(x);",
        "look(x);",
        [
            ("x = X;", "x = X;"),
            ("x = pick(&z, X);", "x = pick(&z, X);"),
            ("x = first(&z, X);", "x = first(&z, X);"),
            ("x = first(X, &z);", "x = first(X, &z);"),
            ("x = [X][0];", "x = [X][0];"),
            ("x = (X, 1).0;", "x = (X, 1).0;"),
            ("x = pick(X, X);", "x = pick(X, X);"),
            ("x = [X].iter().copied().max() orelse return;", "x = [X].iter().copied().max().unwrap();"),
            ("x = [X, &z].into_iter().last() orelse return;", "x = [X, &z].into_iter().last().unwrap();"),
        ],
    ),
]


def stores(length, most):
    heads = ("fn {n}() effects [alloc, trap] {{ let z: i64 = 1; {body} }}", "fn {n}() {{ let z: i64 = 1; {body} }}")
    bodies = []
    for *made, used_op, used_rs, ways in STORES:
        for way in ways:
            both = [(m, w.replace("X", "&c"), u, c) for m, w, u, c in zip(made, way, (used_op, used_rs), ("var c: i64 = 2;", "let mut c: i64 = 2;"))]
            # It is used after `c` has ended, after `c` has changed, and while all is well.
            bodies.append(tuple(f"{m} {{ let c: i64 = 2; {w} }} {u}" for m, w, u, _ in both))
            bodies.append(tuple(f"{m} {c} {{ {w} }} c = 3; {u}" for m, w, u, c in both))
            bodies.append(tuple(f"let c: i64 = 2; {m} {{ {w} }} {u}" for m, w, u, _ in both))
    return [STORES_OP, STORES_RS], heads, bodies


def refused(first, lines, problems):
    """For each function with a mistake its first message."""
    out = {}
    for line, message in problems:
        if line < first:
            sys.exit(f"a mistake in what stands before the functions: {message}")
        out.setdefault(line - first, message)
    return out


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("what", choices=["arguments", "statements", "sequences", "choices", "stores"])
    p.add_argument("--opc", default=os.path.join(ROOT, "compiler/target/release/opc"))
    p.add_argument("--length", type=int, default=2)
    p.add_argument("--most", type=int, default=15000)
    p.add_argument("--show", type=int, default=20)
    a = p.parse_args()
    before, heads, bodies = globals()[a.what](a.length, a.most)
    before[1] = "#![allow(warnings)]\n" + before[1]
    with tempfile.TemporaryDirectory() as d:
        files = [os.path.join(d, "short.op"), os.path.join(d, "short.rs")]
        for i, f in enumerate(files):
            with open(f, "w") as out:
                out.write(before[i] + "".join(heads[i].format(n=f"f_{k}", body=b[i]) + "\n" for k, b in enumerate(bodies)) + ("fn main() {}\n" if i else ""))
        r = subprocess.run(["rustc", "--edition", "2021", "--emit=metadata", "--error-format=json", "-o", os.path.join(d, "short.rmeta"), files[1]], capture_output=True, text=True)
        errors = [e for e in map(json.loads, r.stderr.splitlines()) if e.get("level") == "error"]
        rust = refused(before[1].count("\n") + 1, bodies, [(s["line_start"], e["message"]) for e in errors for s in e["spans"] if s["is_primary"]])
        r = subprocess.run([a.opc, "check", files[0]], capture_output=True, text=True)
        found = re.finditer(r"error\[([^\]]*)\]: (.*)\n\s*--> [^:]*:(\d+)", r.stdout + r.stderr)
        opoka = refused(before[0].count("\n") + 1, bodies, [(int(m[3]), f"{m[1]} {m[2]}") for m in found])
    left = 0
    for who, one, other in (("Rust", rust, opoka), ("Opoka", opoka, rust)):
        only = sorted(set(one) - set(other))
        rest = [k for k in only if not any(w == who and part in bodies[k][1] and message in one[k] for w, part, message, _ in MEANT)]
        left += len(rest)
        print(f"{who} alone refuses {len(only)}, of which {len(rest)} are not explained")
        for k in rest[: a.show]:
            print(f"    {bodies[k][0]}\n        {one[k][:200]}")
    print(f"{len(bodies)} functions, {len(bodies) - len(opoka)} accepted by Opoka and {len(bodies) - len(rust)} by Rust")
    sys.exit(left > 0)


if __name__ == "__main__":
    main()
