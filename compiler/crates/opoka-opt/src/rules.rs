//! Rewrite rules as data (`rules.txt` describes their form). A rule is read, its types are worked out,
//! and then it can be matched, evaluated for numbers, or written as a question for an SMT solver.

use opoka_lir::fold::{self, mask, signed, Bits};
use opoka_lir::{Binary, Compare, Convert, Op, Type, Unary, Value};
use rustc_hash::FxHashMap as HashMap;
use std::fmt::Write;

/// The operation of a node.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Head {
    Unary(Unary),
    Binary(Binary),
    Compare(Predicate),
    Convert(Convert),
    Select,
}

/// The comparison of a node: one, or the one that `?P` stands for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Predicate {
    One(Compare),
    Any,
    Opposite,
    Exchanged,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Node {
    /// A value, by the number of its letter.
    Value(usize),
    /// A constant, by the number of its letter.
    Constant(usize),
    Number(Number),
    Op(Head, Vec<Term>),
}

/// A node with the class of its type.
#[derive(Clone, PartialEq, Debug)]
pub struct Term {
    pub node: Node,
    pub class: usize,
}

impl Term {
    /// Whether it has a comparison like this somewhere.
    fn has(&self, f: &dyn Fn(&Predicate) -> bool) -> bool {
        matches!(&self.node, Node::Op(h, args) if matches!(h, Head::Compare(p) if f(p)) || args.iter().any(|a| a.has(f)))
    }
}

/// A number that is calculated from constants, modulo the width of its type.
#[derive(Clone, PartialEq, Debug)]
pub enum Number {
    Literal(i128),
    Constant(usize),
    Width,
    WidthOf(usize),
    Least,
    Log2(Box<Number>),
    Not(Box<Number>),
    Two(Binary, Box<Number>, Box<Number>),
}

#[derive(Clone, PartialEq, Debug)]
pub enum Condition {
    Power(Number, usize),
    Compare(Compare, Number, Number, usize),
    /// The first type has fewer bits than the second.
    Narrower(usize, usize),
}

/// What is known about a type: that it is an `i8`, or nothing.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Class {
    Any,
    Bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Rule {
    pub name: String,
    /// The rule without its name, in one form.
    pub text: String,
    pub from: Term,
    pub to: Term,
    pub conditions: Vec<Condition>,
    pub values: usize,
    pub constants: usize,
    pub classes: Vec<Class>,
}

// ---- reading ----

struct Reader<'t> {
    rest: &'t str,
    values: Vec<String>,
    constants: Vec<String>,
    /// Which class each class has become one with.
    same: Vec<usize>,
    bools: Vec<usize>,
    names: HashMap<String, usize>,
    /// The first has to have fewer bits than the second.
    narrower: Vec<(usize, usize)>,
}

type Parsed<T> = Result<T, String>;

pub fn opposite(c: Compare) -> Compare {
    use Compare::*;
    match c {
        Equal => NotEqual,
        NotEqual => Equal,
        LessSigned => GreaterEqualSigned,
        LessEqualSigned => GreaterSigned,
        GreaterSigned => LessEqualSigned,
        GreaterEqualSigned => LessSigned,
        LessUnsigned => GreaterEqualUnsigned,
        LessEqualUnsigned => GreaterUnsigned,
        GreaterUnsigned => LessEqualUnsigned,
        GreaterEqualUnsigned => LessUnsigned,
    }
}
/// The comparison that says the same about exchanged operands.
pub fn exchanged(c: Compare) -> Compare {
    use Compare::*;
    match c {
        Equal | NotEqual => c,
        LessSigned => GreaterSigned,
        LessEqualSigned => GreaterEqualSigned,
        GreaterSigned => LessSigned,
        GreaterEqualSigned => LessEqualSigned,
        LessUnsigned => GreaterUnsigned,
        LessEqualUnsigned => GreaterEqualUnsigned,
        GreaterUnsigned => LessUnsigned,
        GreaterEqualUnsigned => LessEqualUnsigned,
    }
}

impl Reader<'_> {
    fn space(&mut self) {
        self.rest = self.rest.trim_start();
    }
    fn takes(&mut self, text: &str) -> bool {
        self.space();
        match self.rest.strip_prefix(text) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }
    fn needs(&mut self, text: &str) -> Parsed<()> {
        if self.takes(text) { Ok(()) } else { Err(format!("`{text}` is expected before `{}`", self.rest)) }
    }
    fn word(&mut self) -> String {
        self.space();
        let n = self.rest.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '?' | '!' | '~' | '-'))).unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(n);
        self.rest = rest;
        word.to_string()
    }
    fn class(&mut self) -> usize {
        self.same.push(self.same.len());
        self.same.len() - 1
    }
    fn root(&self, mut c: usize) -> usize {
        while self.same[c] != c {
            c = self.same[c];
        }
        c
    }
    fn unify(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        self.same[a.max(b)] = a.min(b);
    }
    /// The type that a `:NAME` gives, if there is one.
    fn named(&mut self, class: usize) {
        if self.rest.starts_with(':') {
            self.rest = &self.rest[1..];
            let name = self.word();
            match self.names.get(&name) {
                Some(&c) => self.unify(c, class),
                None => {
                    self.names.insert(name, class);
                }
            }
        }
    }
    fn letter(list: &mut Vec<String>, name: String) -> usize {
        list.iter().position(|n| *n == name).unwrap_or_else(|| {
            list.push(name);
            list.len() - 1
        })
    }

    fn head(&mut self, word: &str) -> Parsed<Head> {
        if let Some(p) = word.strip_prefix("icmp.") {
            return Ok(Head::Compare(match p {
                "?P" => Predicate::Any,
                "!P" => Predicate::Opposite,
                "~P" => Predicate::Exchanged,
                p => Predicate::One(Compare::named(p).ok_or_else(|| format!("there is no comparison `{p}`"))?),
            }));
        }
        if word == "select" {
            return Ok(Head::Select);
        }
        if let Some(op) = Unary::named(word).filter(|op| !matches!(op, Unary::FloatNeg | Unary::FloatAbs | Unary::Sqrt | Unary::Floor | Unary::Ceil | Unary::Truncate | Unary::Nearest)) {
            return Ok(Head::Unary(op));
        }
        if let Some(op) = Binary::named(word).filter(|op| !word.starts_with('f') && *op != Binary::CopySign) {
            return Ok(Head::Binary(op));
        }
        if let Some(how) = Convert::named(word).filter(|h| matches!(h, Convert::Reduce | Convert::ExtendSigned | Convert::ExtendUnsigned)) {
            return Ok(Head::Convert(how));
        }
        Err(format!("there is no operation `{word}` on whole numbers"))
    }

    fn term(&mut self, letters: &mut Vec<usize>) -> Parsed<Term> {
        self.space();
        let class = self.class();
        if self.takes("(") {
            let word = self.word();
            self.named(class);
            let head = self.head(&word)?;
            let mut args = Vec::new();
            while !self.takes(")") {
                if self.rest.is_empty() {
                    return Err("a `)` is missing".into());
                }
                args.push(self.term(letters)?);
            }
            let count = match head {
                Head::Unary(_) | Head::Convert(_) => 1,
                Head::Binary(_) | Head::Compare(_) => 2,
                Head::Select => 3,
            };
            if args.len() != count {
                return Err(format!("`{word}` has {count} operands"));
            }
            match head {
                Head::Unary(_) => self.unify(args[0].class, class),
                Head::Binary(_) => {
                    self.unify(args[0].class, class);
                    self.unify(args[1].class, class);
                }
                Head::Compare(_) => {
                    self.unify(args[0].class, args[1].class);
                    self.bools.push(class);
                }
                Head::Select => {
                    self.bools.push(args[0].class);
                    self.unify(args[1].class, class);
                    self.unify(args[2].class, class);
                }
                Head::Convert(Convert::Reduce) => self.narrower.push((class, args[0].class)),
                Head::Convert(_) => self.narrower.push((args[0].class, class)),
            }
            return Ok(Term { node: Node::Op(head, args), class });
        }
        if self.takes("{") {
            let n = self.number(0)?;
            self.needs("}")?;
            return Ok(Term { node: Node::Number(n), class });
        }
        let word = self.word();
        let first = word.chars().next().ok_or_else(|| format!("a value is expected before `{}`", self.rest))?;
        let node = if first.is_ascii_digit() || first == '-' {
            Node::Number(Number::Literal(word.parse().map_err(|_| format!("`{word}` is no number"))?))
        } else if first.is_ascii_uppercase() {
            Node::Constant(Self::letter(&mut self.constants, word))
        } else {
            let v = Self::letter(&mut self.values, word);
            // All places of a letter have its type.
            if v == letters.len() {
                letters.push(class);
            }
            self.unify(letters[v], class);
            Node::Value(v)
        };
        self.named(class);
        Ok(Term { node, class })
    }

    /// A number between braces, by the usual order of operations.
    fn number(&mut self, level: usize) -> Parsed<Number> {
        const LEVELS: [&[(&str, Binary)]; 5] = [&[("|", Binary::Or), ("^", Binary::Xor)], &[("&", Binary::And)], &[("<<", Binary::Shl), (">>", Binary::ShrUnsigned)], &[("+", Binary::Add), ("-", Binary::Sub)], &[("*", Binary::Mul)]];
        let Some(ops) = LEVELS.get(level) else { return self.simple() };
        let mut a = self.number(level + 1)?;
        'more: loop {
            for (sign, op) in *ops {
                if self.takes(sign) {
                    a = Number::Two(*op, Box::new(a), Box::new(self.number(level + 1)?));
                    continue 'more;
                }
            }
            return Ok(a);
        }
    }
    fn simple(&mut self) -> Parsed<Number> {
        if self.takes("(") {
            let n = self.number(0)?;
            self.needs(")")?;
            return Ok(n);
        }
        if self.takes("~") {
            return Ok(Number::Not(Box::new(self.simple()?)));
        }
        self.space();
        // A sign belongs to a literal.
        let digits = self.rest.strip_prefix('-').unwrap_or(self.rest);
        let n = digits.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(digits.len()) + self.rest.len() - digits.len();
        let (word, rest) = self.rest.split_at(n);
        self.rest = rest;
        Ok(match word {
            "width" if self.takes("(") => {
                let name = self.word();
                self.needs(")")?;
                Number::WidthOf(*self.names.get(&name).ok_or_else(|| format!("no type has the name `{name}`"))?)
            }
            "width" => Number::Width,
            "least" => Number::Least,
            "log2" => {
                self.needs("(")?;
                let n = self.number(0)?;
                self.needs(")")?;
                Number::Log2(Box::new(n))
            }
            w if w.starts_with(|c: char| c.is_ascii_uppercase()) => {
                Number::Constant(self.constants.iter().position(|c| c == w).ok_or_else(|| format!("the pattern has no constant `{w}`"))?)
            }
            w => Number::Literal(w.parse().map_err(|_| format!("`{w}` is no number"))?),
        })
    }

    /// The type that a number in a condition has: that of a constant in it.
    fn class_of(&self, n: &Number, constants: &[usize]) -> Option<usize> {
        match n {
            Number::Constant(c) => Some(constants[*c]),
            Number::Log2(a) | Number::Not(a) => self.class_of(a, constants),
            Number::Two(_, a, b) => self.class_of(a, constants).or_else(|| self.class_of(b, constants)),
            _ => None,
        }
    }

    fn condition(&mut self, constants: &[usize]) -> Parsed<Condition> {
        if self.takes("power(") {
            let n = self.number(0)?;
            self.needs(")")?;
            let class = self.class_of(&n, constants).ok_or("`power` needs a constant of the pattern")?;
            return Ok(Condition::Power(n, class));
        }
        // Two types.
        let before = self.rest;
        let name = self.word();
        if let Some(a) = self.names.get(&name).copied()
            && self.takes("<") {
                let other = self.word();
                let b = *self.names.get(&other).ok_or_else(|| format!("no type has the name `{other}`"))?;
                return Ok(Condition::Narrower(a, b));
            }
        self.rest = before;
        let side = |r: &mut Self| if r.takes("{") { let n = r.number(0)?; r.needs("}").map(|_| n) } else { r.simple() };
        let a = side(self)?;
        let ops = [("==", Compare::Equal), ("!=", Compare::NotEqual), ("u<=", Compare::LessEqualUnsigned), ("u<", Compare::LessUnsigned), ("s<=", Compare::LessEqualSigned), ("s<", Compare::LessSigned)];
        let op = ops.iter().find(|o| self.takes(o.0)).ok_or_else(|| format!("a comparison is expected before `{}`", self.rest))?.1;
        let b = side(self)?;
        let class = self.class_of(&a, constants).or_else(|| self.class_of(&b, constants)).ok_or("a condition needs a constant of the pattern")?;
        Ok(Condition::Compare(op, a, b, class))
    }
}

/// The classes of the constants of a term, by their numbers.
fn constants(t: &Term, out: &mut Vec<(usize, usize)>) {
    match &t.node {
        Node::Constant(c) => out.push((*c, t.class)),
        Node::Op(_, args) => args.iter().for_each(|a| constants(a, out)),
        _ => {}
    }
}

fn parse(name: &str, text: &str) -> Parsed<Rule> {
    let mut r = Reader { rest: text, values: Vec::new(), constants: Vec::new(), same: Vec::new(), bools: Vec::new(), names: HashMap::default(), narrower: Vec::new() };
    let mut letters = Vec::new();
    let from = r.term(&mut letters)?;
    if !matches!(from.node, Node::Op(..)) {
        return Err("a pattern is an operation".into());
    }
    let (values, count) = (r.values.len(), r.constants.len());
    r.needs("=>")?;
    let to = r.term(&mut letters)?;
    if from.has(&|p| matches!(p, Predicate::Opposite | Predicate::Exchanged)) {
        return Err("`!P` and `~P` belong into the replacement".into());
    }
    if to.has(&|p| !matches!(p, Predicate::One(_))) && !from.has(&|p| matches!(p, Predicate::Any)) {
        return Err("the pattern has no comparison `?P`".into());
    }
    if r.values.len() > values || r.constants.len() > count {
        return Err("the replacement has a letter that the pattern does not have".into());
    }
    if values > MOST || count > MOST {
        return Err(format!("a rule has at most {MOST} letters of a kind"));
    }
    r.unify(from.class, to.class);
    let mut found = Vec::new();
    constants(&from, &mut found);
    constants(&to, &mut found);
    let mut of = vec![usize::MAX; count];
    for (c, class) in found {
        if of[c] == usize::MAX {
            of[c] = class;
        }
        r.unify(of[c], class);
    }
    let mut conditions = Vec::new();
    if r.takes("if ") {
        conditions.push(r.condition(&of)?);
        while r.takes("and ") {
            conditions.push(r.condition(&of)?);
        }
    }
    r.space();
    if !r.rest.is_empty() {
        return Err(format!("`{}` is left over", r.rest));
    }
    conditions.extend(r.narrower.iter().map(|(a, b)| Condition::Narrower(*a, *b)));
    // Numbers for the classes, without gaps.
    let roots: Vec<usize> = (0..r.same.len()).filter(|c| r.root(*c) == *c).collect();
    let number = |c: usize| roots.iter().position(|x| *x == r.root(c)).expect("a root");
    let classes = roots.iter().map(|c| if r.bools.iter().any(|b| r.root(*b) == *c) { Class::Bool } else { Class::Any }).collect();
    fn renumber(t: &mut Term, f: &dyn Fn(usize) -> usize) {
        t.class = f(t.class);
        match &mut t.node {
            Node::Op(_, args) => args.iter_mut().for_each(|a| renumber(a, f)),
            Node::Number(n) => in_number(n, f),
            _ => {}
        }
    }
    fn in_number(n: &mut Number, f: &dyn Fn(usize) -> usize) {
        match n {
            Number::WidthOf(c) => *c = f(*c),
            Number::Log2(a) | Number::Not(a) => in_number(a, f),
            Number::Two(_, a, b) => {
                in_number(a, f);
                in_number(b, f);
            }
            _ => {}
        }
    }
    let (mut from, mut to) = (from, to);
    renumber(&mut from, &number);
    renumber(&mut to, &number);
    for c in &mut conditions {
        match c {
            Condition::Power(n, class) => {
                in_number(n, &number);
                *class = number(*class);
            }
            Condition::Compare(_, a, b, class) => {
                in_number(a, &number);
                in_number(b, &number);
                *class = number(*class);
            }
            Condition::Narrower(a, b) => (*a, *b) = (number(*a), number(*b)),
        }
    }
    let mut known = vec![false; roots.len()];
    fn seen(t: &Term, known: &mut [bool]) {
        known[t.class] = true;
        if let Node::Op(_, args) = &t.node {
            args.iter().for_each(|a| seen(a, known));
        }
    }
    seen(&from, &mut known);
    if known.contains(&false) {
        return Err("the pattern does not say which type a part of the replacement has".into());
    }
    if roots.len() > MOST {
        return Err(format!("a rule has at most {MOST} different types"));
    }
    Ok(Rule { name: name.into(), text: text.split_whitespace().collect::<Vec<_>>().join(" "), from, to, conditions, values, constants: count, classes })
}

/// Reads rules, one in each line. An error says in which line it is.
pub fn read(text: &str) -> Result<Vec<Rule>, String> {
    let mut out: Vec<Rule> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        let rule = line.split_once(": ").ok_or_else(|| "a rule begins with its name and `: `".to_string()).and_then(|(name, rest)| parse(name.trim(), rest.trim()));
        let rule = rule.map_err(|e| format!("line {}: {e}", i + 1))?;
        if out.iter().any(|r| r.name == rule.name) {
            return Err(format!("line {}: the name `{}` is there twice", i + 1, rule.name));
        }
        out.push(rule);
    }
    Ok(out)
}

// ---- numbers and types ----

/// How many letters of each kind, and how many different types, a rule can have.
const MOST: usize = 6;

/// What the letters of a rule stand for.
#[derive(Clone, Copy, Default, Debug)]
pub struct Bound {
    pub values: [Option<Value>; MOST],
    pub constants: [Option<Bits>; MOST],
    pub types: [Option<Type>; MOST],
    pub predicate: Option<Compare>,
}

impl Rule {
    fn bound(&self) -> Bound {
        let mut b = Bound::default();
        for (t, c) in b.types.iter_mut().zip(&self.classes) {
            *t = (*c == Class::Bool).then_some(Type::I8);
        }
        b
    }
    fn bound_to(&self, constants: &[Bits], types: &[Type], predicate: Option<Compare>) -> Bound {
        let mut b = Bound { predicate, ..Bound::default() };
        b.constants.iter_mut().zip(constants).for_each(|(b, c)| *b = Some(*c));
        b.types.iter_mut().zip(types).for_each(|(b, t)| *b = Some(*t));
        b
    }
}

fn number(n: &Number, b: &Bound, ty: Type) -> Bits {
    let v = match n {
        Number::Literal(v) => *v as Bits,
        Number::Constant(c) => b.constants[*c].expect("the pattern has it"),
        Number::Width => ty.bits() as Bits,
        Number::WidthOf(c) => b.types[*c].expect("the pattern has it").bits() as Bits,
        Number::Least => fold::least(ty) as Bits,
        Number::Log2(a) => (127 - (number(a, b, ty) | 1).leading_zeros()) as Bits,
        Number::Not(a) => !number(a, b, ty),
        Number::Two(op, x, y) => {
            let (x, y) = (number(x, b, ty), number(y, b, ty));
            fold::binary(*op, ty, x, y).expect("it is always defined")
        }
    };
    v & mask(ty)
}

pub fn predicate(p: Predicate, b: &Bound) -> Compare {
    let any = || b.predicate.expect("the pattern has it");
    match p {
        Predicate::One(c) => c,
        Predicate::Any => any(),
        Predicate::Opposite => opposite(any()),
        Predicate::Exchanged => exchanged(any()),
    }
}

fn allowed(c: &Condition, b: &Bound) -> bool {
    let ty = |c: usize| b.types[c].expect("the pattern has it");
    match c {
        Condition::Power(n, class) => number(n, b, ty(*class)).is_power_of_two(),
        Condition::Compare(op, x, y, class) => fold::holds(*op, ty(*class), number(x, b, ty(*class)), number(y, b, ty(*class))),
        Condition::Narrower(x, y) => ty(*x).bits() < ty(*y).bits(),
    }
}

// ---- matching ----

/// What an optimiser knows about values, and how it makes new ones.
pub trait Site {
    fn ty(&self, v: Value) -> Type;
    /// The operation that gives a value, if it is one that a rule can look into.
    fn op(&self, v: Value) -> Option<&Op>;
    fn make(&mut self, op: Op, ty: Type) -> Value;
}

/// What an operation becomes.
#[derive(Debug, PartialEq)]
pub enum Becomes {
    Value(Value),
    Op(Op),
}

fn match_op(t: &Term, op: &Op, ty: Type, s: &dyn Site, b: &mut Bound) -> bool {
    let Node::Op(head, args) = &t.node else { return false };
    if !same_type(t.class, ty, b) {
        return false;
    }
    let given: Vec<Value> = match (head, op) {
        (Head::Unary(x), Op::Unary(y, v)) if x == y => vec![*v],
        (Head::Binary(x), Op::Binary(y, v, w)) if x == y => vec![*v, *w],
        (Head::Convert(x), Op::Convert(y, v, _)) if x == y => vec![*v],
        (Head::Select, Op::Select(c, v, w)) => vec![*c, *v, *w],
        (Head::Compare(p), Op::Compare(y, v, w)) => {
            match p {
                Predicate::One(x) if x != y => return false,
                Predicate::Any if b.predicate.is_some_and(|p| p != *y) => return false,
                Predicate::Any => b.predicate = Some(*y),
                _ => {}
            }
            vec![*v, *w]
        }
        _ => return false,
    };
    let start = *b;
    if given.iter().zip(args).all(|(v, a)| match_value(a, *v, s, b)) {
        return true;
    }
    // The order of the operands may be the other one.
    let either = match (head, op) {
        (Head::Binary(x), _) => commutes(*x),
        (Head::Compare(_), Op::Compare(y, ..)) => matches!(y, Compare::Equal | Compare::NotEqual),
        _ => false,
    };
    *b = start;
    either && match_value(&args[0], given[1], s, b) && match_value(&args[1], given[0], s, b)
}
/// Whether the order of its operands does not matter.
pub fn commutes(op: Binary) -> bool {
    use Binary::*;
    matches!(op, Add | Mul | And | Or | Xor | MinSigned | MinUnsigned | MaxSigned | MaxUnsigned | FloatAdd | FloatMul)
}
fn same_type(class: usize, ty: Type, b: &mut Bound) -> bool {
    ty.is_int() && *b.types[class].get_or_insert(ty) == ty
}
fn match_value(t: &Term, v: Value, s: &dyn Site, b: &mut Bound) -> bool {
    let ty = s.ty(v);
    if !same_type(t.class, ty, b) {
        return false;
    }
    let constant = || if let Some(Op::Int(_, n)) = s.op(v) { Some(*n) } else { None };
    match &t.node {
        Node::Value(i) => *b.values[*i].get_or_insert(v) == v,
        Node::Constant(i) => constant().is_some_and(|n| *b.constants[*i].get_or_insert(n) == n),
        Node::Number(n) => constant().is_some_and(|x| x == number(n, b, ty)),
        Node::Op(..) => s.op(v).is_some_and(|op| match_op(t, op, ty, s, b)),
    }
}

/// Makes what a term of the replacement stands for.
fn build(t: &Term, b: &Bound, s: &mut dyn Site) -> Becomes {
    let ty = b.types[t.class].expect("the pattern has it");
    match &t.node {
        Node::Value(i) => Becomes::Value(b.values[*i].expect("the pattern has it")),
        Node::Constant(i) => Becomes::Op(Op::Int(ty, b.constants[*i].expect("the pattern has it"))),
        Node::Number(n) => Becomes::Op(Op::Int(ty, number(n, b, ty))),
        Node::Op(head, args) => {
            let v: Vec<Value> = args.iter().map(|a| match build(a, b, s) {
                Becomes::Value(v) => v,
                Becomes::Op(op) => s.make(op, b.types[a.class].expect("the pattern has it")),
            }).collect();
            Becomes::Op(match head {
                Head::Unary(op) => Op::Unary(*op, v[0]),
                Head::Binary(op) => Op::Binary(*op, v[0], v[1]),
                Head::Compare(p) => Op::Compare(predicate(*p, b), v[0], v[1]),
                Head::Convert(how) => Op::Convert(*how, v[0], ty),
                Head::Select => Op::Select(v[0], v[1], v[2]),
            })
        }
    }
}

/// Rules, by the operation at the top of their patterns.
#[derive(Default)]
pub struct Rules {
    pub list: Vec<Rule>,
    by_head: HashMap<String, Vec<usize>>,
}

/// A name for the operation at the top.
fn top(op: &Op) -> Option<&'static str> {
    Some(match op {
        Op::Unary(op, _) => op.name(),
        Op::Binary(op, ..) => op.name(),
        Op::Compare(..) => "icmp",
        Op::Convert(how, ..) => how.name(),
        Op::Select(..) => "select",
        _ => return None,
    })
}

impl Rules {
    pub fn new(list: Vec<Rule>) -> Rules {
        let mut by_head: HashMap<String, Vec<usize>> = HashMap::default();
        for (i, r) in list.iter().enumerate() {
            let Node::Op(head, _) = &r.from.node else { continue };
            let name = match head {
                Head::Unary(op) => op.name(),
                Head::Binary(op) => op.name(),
                Head::Compare(_) => "icmp",
                Head::Convert(how) => how.name(),
                Head::Select => "select",
            };
            by_head.entry(name.into()).or_default().push(i);
        }
        Rules { list, by_head }
    }

    /// The first rule that fits an operation, and what it makes of it.
    pub fn apply(&self, op: &Op, ty: Type, s: &mut dyn Site) -> Option<(usize, Becomes)> {
        for &i in self.by_head.get(top(op)?)? {
            let r = &self.list[i];
            let mut b = r.bound();
            if match_op(&r.from, op, ty, s, &mut b) && r.conditions.iter().all(|c| allowed(c, &b)) {
                let new = build(&r.to, &b, s);
                // A rule that only exchanges operands could be applied forever.
                if !matches!(&new, Becomes::Op(o) if o == op) {
                    return Some((i, new));
                }
            }
        }
        None
    }
}

// ---- evaluating, for tests ----

/// Numbers for the letters of a rule.
pub struct Numbers {
    pub values: Vec<Bits>,
    pub bound: Bound,
}

fn evaluate(t: &Term, n: &Numbers) -> Option<Bits> {
    let ty = n.bound.types[t.class].expect("each class has a type");
    Some(match &t.node {
        Node::Value(i) => n.values[*i] & mask(ty),
        Node::Constant(i) => n.bound.constants[*i].expect("given") & mask(ty),
        Node::Number(x) => number(x, &n.bound, ty),
        Node::Op(head, args) => {
            let v: Vec<Option<Bits>> = args.iter().map(|a| evaluate(a, n)).collect();
            let of = n.bound.types[args[0].class].expect("each class has a type");
            match head {
                Head::Unary(op) => fold::unary(*op, ty, v[0]?)?,
                Head::Binary(op) => fold::binary(*op, ty, v[0]?, v[1]?)?,
                Head::Compare(p) => fold::compare(predicate(*p, &n.bound), of, v[0]?, v[1]?)?,
                Head::Convert(how) => fold::convert(*how, of, ty, v[0]?)?,
                // Operands are calculated before the choice, so all have to be defined.
                Head::Select => {
                    let (c, x, y) = (v[0]?, v[1]?, v[2]?);
                    if c != 0 { x } else { y }
                }
            }
        }
    })
}

impl Rule {
    /// The combinations of types that the rule is about, out of some types.
    pub fn types(&self, some: &[Type]) -> Vec<Vec<Type>> {
        let mut out: Vec<Vec<Type>> = vec![Vec::new()];
        for c in &self.classes {
            let choices: &[Type] = if *c == Class::Bool { &[Type::I8] } else { some };
            out = out.iter().flat_map(|o| choices.iter().map(move |t| o.iter().copied().chain([*t]).collect())).collect();
        }
        out.retain(|types| self.conditions.iter().all(|c| if let Condition::Narrower(a, b) = c { types[*a].bits() < types[*b].bits() } else { true }));
        out
    }
    /// The comparisons that `?P` stands for, or one of none.
    pub fn predicates(&self) -> Vec<Option<Compare>> {
        if self.from.has(&|p| matches!(p, Predicate::Any)) { Compare::ALL.iter().map(|c| Some(*c)).collect() } else { vec![None] }
    }
    /// Numbers for which the rule is wrong: the pattern is defined, and the replacement gives something
    /// else or is not defined.
    pub fn is_wrong_for(&self, values: &[Bits], constants: &[Bits], types: &[Type], p: Option<Compare>) -> bool {
        let bound = self.bound_to(constants, types, p);
        if !self.conditions.iter().all(|c| allowed(c, &bound)) {
            return false;
        }
        let n = Numbers { values: values.to_vec(), bound };
        evaluate(&self.from, &n).is_some_and(|v| evaluate(&self.to, &n) != Some(v))
    }
    /// The type of each value letter and of each constant letter.
    pub fn letters(&self, types: &[Type]) -> (Vec<Type>, Vec<Type>) {
        fn go(t: &Term, types: &[Type], v: &mut [Type], c: &mut [Type]) {
            match &t.node {
                Node::Value(i) => v[*i] = types[t.class],
                Node::Constant(i) => c[*i] = types[t.class],
                Node::Op(_, args) => args.iter().for_each(|a| go(a, types, v, c)),
                Node::Number(_) => {}
            }
        }
        let (mut v, mut c) = (vec![Type::I8; self.values], vec![Type::I8; self.constants]);
        go(&self.from, types, &mut v, &mut c);
        (v, c)
    }

    /// What the proof of a rule is about: if this changes, it has to be proved again.
    pub fn fingerprint(&self) -> String {
        blake3::hash(self.text.as_bytes()).to_hex()[..16].to_string()
    }

    // ---- proving ----

    /// The first constant whose numbers can be counted, because a condition leaves only few: `power(C)`
    /// or `C u< width`. If a question is too hard, it can be asked for each of them.
    pub fn choices(&self, types: &[Type]) -> Option<(usize, Vec<Bits>)> {
        self.conditions.iter().find_map(|c| match c {
            Condition::Power(Number::Constant(c), class) => Some((*c, (0..types[*class].bits()).map(|i| 1 << i).collect())),
            Condition::Compare(Compare::LessUnsigned, Number::Constant(c), Number::Width, class) => Some((*c, (0..types[*class].bits() as Bits).collect())),
            _ => None,
        })
    }

    /// The question for an SMT solver whether the rule is wrong for some numbers of these types. The
    /// answer has to be `unsat`.
    pub fn smt(&self, types: &[Type], p: Option<Compare>) -> String {
        let bound = self.bound_to(&[], types, p);
        let (values, constants) = self.letters(types);
        let mut out = String::from("(set-logic QF_BV)\n");
        for (name, list) in [("v", &values), ("c", &constants)] {
            for (i, t) in list.iter().enumerate() {
                let _ = writeln!(out, "(declare-const {name}{i} (_ BitVec {}))", t.bits());
            }
        }
        for c in &self.conditions {
            if let Some(c) = smt_condition(c, &bound) {
                let _ = writeln!(out, "(assert {c})");
            }
        }
        let (mut defined, mut also) = (Vec::new(), Vec::new());
        let from = smt_term(&self.from, &bound, &mut defined);
        let to = smt_term(&self.to, &bound, &mut also);
        for d in defined {
            let _ = writeln!(out, "(assert {d})");
        }
        let _ = writeln!(out, "(assert (or (distinct {from} {to}){}))", also.iter().map(|d| format!(" (not {d})")).collect::<String>());
        out.push_str("(check-sat)\n");
        out
    }
}

fn literal(v: Bits, ty: Type) -> String {
    format!("(_ bv{} {})", v & mask(ty), ty.bits())
}

fn smt_number(n: &Number, b: &Bound, ty: Type) -> String {
    match n {
        Number::Literal(v) => literal(*v as Bits, ty),
        Number::Constant(c) => format!("c{c}"),
        Number::Width => literal(ty.bits() as Bits, ty),
        Number::WidthOf(c) => literal(b.types[*c].expect("each class has a type").bits() as Bits, ty),
        Number::Least => literal(fold::least(ty) as Bits, ty),
        // The highest bit that is set decides.
        Number::Log2(a) => {
            let a = smt_number(a, b, ty);
            (0..ty.bits()).fold(literal(0, ty), |other, i| format!("(ite (= ((_ extract {i} {i}) {a}) #b1) {} {other})", literal(i as Bits, ty)))
        }
        Number::Not(a) => format!("(bvnot {})", smt_number(a, b, ty)),
        Number::Two(op, x, y) => smt_binary(*op, ty, &smt_number(x, b, ty), &smt_number(y, b, ty)),
    }
}

fn smt_condition(c: &Condition, b: &Bound) -> Option<String> {
    let ty = |c: usize| b.types[c].expect("each class has a type");
    match c {
        Condition::Power(n, class) => {
            let (n, zero, one) = (smt_number(n, b, ty(*class)), literal(0, ty(*class)), literal(1, ty(*class)));
            Some(format!("(and (distinct {n} {zero}) (= (bvand {n} (bvsub {n} {one})) {zero}))"))
        }
        Condition::Compare(op, x, y, class) => Some(smt_compare(*op, &smt_number(x, b, ty(*class)), &smt_number(y, b, ty(*class)))),
        // The types have been chosen so.
        Condition::Narrower(..) => None,
    }
}

fn smt_compare(op: Compare, x: &str, y: &str) -> String {
    let name = match op {
        Compare::Equal => "=",
        Compare::NotEqual => "distinct",
        Compare::LessSigned => "bvslt",
        Compare::LessEqualSigned => "bvsle",
        Compare::GreaterSigned => "bvsgt",
        Compare::GreaterEqualSigned => "bvsge",
        Compare::LessUnsigned => "bvult",
        Compare::LessEqualUnsigned => "bvule",
        Compare::GreaterUnsigned => "bvugt",
        Compare::GreaterEqualUnsigned => "bvuge",
    };
    format!("({name} {x} {y})")
}

fn smt_binary(op: Binary, ty: Type, x: &str, y: &str) -> String {
    let shift = |name: &str| format!("({name} {x} (bvand {y} {}))", literal(ty.bits() as Bits - 1, ty));
    let choose = |name: &str| format!("(ite ({name} {x} {y}) {x} {y})");
    let plain = |name: &str| format!("({name} {x} {y})");
    match op {
        Binary::Add => plain("bvadd"),
        Binary::Sub => plain("bvsub"),
        Binary::Mul => plain("bvmul"),
        Binary::DivSigned => plain("bvsdiv"),
        Binary::DivUnsigned => plain("bvudiv"),
        Binary::RemSigned => plain("bvsrem"),
        Binary::RemUnsigned => plain("bvurem"),
        Binary::And => plain("bvand"),
        Binary::Or => plain("bvor"),
        Binary::Xor => plain("bvxor"),
        Binary::Shl => shift("bvshl"),
        Binary::ShrSigned => shift("bvashr"),
        Binary::ShrUnsigned => shift("bvlshr"),
        Binary::MinSigned => choose("bvslt"),
        Binary::MinUnsigned => choose("bvult"),
        Binary::MaxSigned => choose("bvsgt"),
        Binary::MaxUnsigned => choose("bvugt"),
        _ => unreachable!("rules are about whole numbers"),
    }
}

/// A term as a bit vector. What has to hold for it to be defined goes to `defined`.
fn smt_term(t: &Term, b: &Bound, defined: &mut Vec<String>) -> String {
    let ty = b.types[t.class].expect("each class has a type");
    match &t.node {
        Node::Value(i) => format!("v{i}"),
        Node::Constant(i) => format!("c{i}"),
        Node::Number(n) => smt_number(n, b, ty),
        Node::Op(head, args) => {
            let v: Vec<String> = args.iter().map(|a| smt_term(a, b, defined)).collect();
            let of = b.types[args[0].class].expect("each class has a type");
            match head {
                Head::Unary(op) => smt_unary(*op, ty, &v[0]),
                Head::Binary(op) => {
                    if matches!(op, Binary::DivSigned | Binary::DivUnsigned | Binary::RemSigned | Binary::RemUnsigned) {
                        defined.push(format!("(distinct {} {})", v[1], literal(0, ty)));
                    }
                    if matches!(op, Binary::DivSigned | Binary::RemSigned) {
                        defined.push(format!("(not (and (= {} {}) (= {} {})))", v[0], literal(fold::least(ty) as Bits, ty), v[1], literal(Bits::MAX, ty)));
                    }
                    smt_binary(*op, ty, &v[0], &v[1])
                }
                Head::Compare(p) => format!("(ite {} {} {})", smt_compare(predicate(*p, b), &v[0], &v[1]), literal(1, ty), literal(0, ty)),
                Head::Convert(Convert::Reduce) => format!("((_ extract {} 0) {})", ty.bits() - 1, v[0]),
                Head::Convert(Convert::ExtendSigned) => format!("((_ sign_extend {}) {})", ty.bits() - of.bits(), v[0]),
                Head::Convert(_) => format!("((_ zero_extend {}) {})", ty.bits() - of.bits(), v[0]),
                Head::Select => format!("(ite (distinct {} {}) {} {})", v[0], literal(0, Type::I8), v[1], v[2]),
            }
        }
    }
}

fn smt_unary(op: Unary, ty: Type, x: &str) -> String {
    let n = ty.bits();
    let pieces = |step: u32| {
        let parts: Vec<String> = (0..n / step).map(|i| format!("((_ extract {} {}) {x})", i * step + step - 1, i * step)).collect();
        if parts.len() == 1 { parts[0].clone() } else { format!("(concat {})", parts.join(" ")) }
    };
    let bit = |i: u32| format!("(= ((_ extract {i} {i}) {x}) #b1)");
    match op {
        Unary::Neg => format!("(bvneg {x})"),
        Unary::Not => format!("(bvnot {x})"),
        // The lowest piece comes first in the result, which turns the order around.
        Unary::SwapBytes => pieces(8),
        Unary::ReverseBits => pieces(1),
        Unary::CountOnes => (0..n).fold(literal(0, ty), |sum, i| format!("(bvadd {sum} (ite {} {} {}))", bit(i), literal(1, ty), literal(0, ty))),
        Unary::TrailingZeros => (0..n).rev().fold(literal(n as Bits, ty), |other, i| format!("(ite {} {} {other})", bit(i), literal(i as Bits, ty))),
        Unary::LeadingZeros => (0..n).fold(literal(n as Bits, ty), |other, i| format!("(ite {} {} {other})", bit(i), literal((n - 1 - i) as Bits, ty))),
        _ => unreachable!("rules are about whole numbers"),
    }
}

/// A number of a type with its sign, for messages.
pub fn shown(v: Bits, ty: Type) -> String {
    let s = signed(ty, v);
    if s < 0 { format!("{v} ({s})") } else { v.to_string() }
}
