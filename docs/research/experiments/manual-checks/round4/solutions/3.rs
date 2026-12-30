use std::collections::HashMap;
use std::fmt;
use std::io::Read;
use std::rc::Rc;

enum Expr {
    Number(i64),
    Name(String),
    Math(char, Box<Expr>, Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    Let(String, Box<Expr>, Box<Expr>),
    Fn(Rc<(String, Expr)>),
    Call(Box<Expr>, Box<Expr>),
}

#[derive(Clone)]
enum Value {
    Number(i64),
    Fn(Rc<(String, Expr)>, Env),
}

type Env = Option<Rc<Binding>>;

struct Binding {
    name: String,
    value: Value,
    outer: Env,
}

enum Error {
    Syntax,
    Unknown(String),
    NotANumber,
    NotAFunction,
    Overflow,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Syntax => write!(f, "syntax"),
            Error::Unknown(n) => write!(f, "unknown {n}"),
            Error::NotANumber => write!(f, "not a number"),
            Error::NotAFunction => write!(f, "not a function"),
            Error::Overflow => write!(f, "overflow"),
        }
    }
}

fn is_name(t: &str) -> bool {
    !t.is_empty() && !["def", "let", "if", "fn"].contains(&t) && t.bytes().all(|b| b.is_ascii_lowercase())
}

struct Reader<'a> {
    tokens: Vec<&'a str>,
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(line: &'a str) -> Self {
        let mut tokens = Vec::new();
        let mut start = 0;
        for (i, c) in line.char_indices() {
            if c.is_whitespace() || c == '(' || c == ')' {
                if start < i {
                    tokens.push(&line[start..i]);
                }
                if !c.is_whitespace() {
                    tokens.push(&line[i..i + 1]);
                }
                start = i + c.len_utf8();
            }
        }
        if start < line.len() {
            tokens.push(&line[start..]);
        }
        Reader { tokens, at: 0 }
    }

    fn next(&mut self) -> Result<&'a str, Error> {
        self.at += 1;
        self.tokens.get(self.at - 1).copied().ok_or(Error::Syntax)
    }

    fn expect(&mut self, t: &str) -> Result<(), Error> {
        if self.next()? == t { Ok(()) } else { Err(Error::Syntax) }
    }

    fn name(&mut self) -> Result<String, Error> {
        let t = self.next()?;
        if is_name(t) { Ok(t.to_string()) } else { Err(Error::Syntax) }
    }

    fn boxed(&mut self) -> Result<Box<Expr>, Error> {
        Ok(Box::new(self.expr()?))
    }

    fn expr(&mut self) -> Result<Expr, Error> {
        let t = self.next()?;
        if t != "(" {
            if is_name(t) {
                return Ok(Expr::Name(t.to_string()));
            }
            let digits = t.strip_prefix('-').unwrap_or(t);
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(Error::Syntax);
            }
            return t.parse().map(Expr::Number).map_err(|_| Error::Syntax);
        }
        let e = match self.next()? {
            op @ ("+" | "-" | "*" | "<") => Expr::Math(op.chars().next().unwrap(), self.boxed()?, self.boxed()?),
            "if" => Expr::If(self.boxed()?, self.boxed()?, self.boxed()?),
            "let" => Expr::Let(self.name()?, self.boxed()?, self.boxed()?),
            "fn" => Expr::Fn(Rc::new((self.name()?, self.expr()?))),
            _ => {
                self.at -= 1;
                Expr::Call(self.boxed()?, self.boxed()?)
            }
        };
        self.expect(")")?;
        Ok(e)
    }
}

type World = HashMap<String, Value>;

fn number(v: &Value) -> Result<i64, Error> {
    match v {
        Value::Number(n) => Ok(*n),
        Value::Fn(..) => Err(Error::NotANumber),
    }
}

fn inside(env: &Env, name: &str, value: Value) -> Env {
    Some(Rc::new(Binding { name: name.to_string(), value, outer: env.clone() }))
}

fn eval(e: &Expr, env: &Env, world: &World) -> Result<Value, Error> {
    match e {
        Expr::Number(n) => Ok(Value::Number(*n)),
        Expr::Name(name) => {
            let mut at = env;
            while let Some(b) = at {
                if b.name == *name {
                    return Ok(b.value.clone());
                }
                at = &b.outer;
            }
            world.get(name).cloned().ok_or_else(|| Error::Unknown(name.clone()))
        }
        Expr::Math(op, a, b) => {
            let (a, b) = (eval(a, env, world)?, eval(b, env, world)?);
            let (a, b) = (number(&a)?, number(&b)?);
            let r = match op {
                '+' => a.checked_add(b),
                '-' => a.checked_sub(b),
                '*' => a.checked_mul(b),
                _ => Some((a < b) as i64),
            };
            r.map(Value::Number).ok_or(Error::Overflow)
        }
        Expr::If(c, a, b) => {
            let c = number(&eval(c, env, world)?)?;
            eval(if c != 0 { a } else { b }, env, world)
        }
        Expr::Let(name, a, b) => {
            let v = eval(a, env, world)?;
            eval(b, &inside(env, name, v), world)
        }
        Expr::Fn(f) => Ok(Value::Fn(f.clone(), env.clone())),
        Expr::Call(f, a) => {
            let f = eval(f, env, world)?;
            let v = eval(a, env, world)?;
            match f {
                Value::Fn(f, outer) => eval(&f.1, &inside(&outer, &f.0, v), world),
                Value::Number(_) => Err(Error::NotAFunction),
            }
        }
    }
}

fn run(line: &str, world: &mut World) -> Result<String, Error> {
    let mut r = Reader::new(line);
    let is_def = r.tokens.starts_with(&["(", "def"]);
    let mut name = String::new();
    if is_def {
        r.at = 2;
        name = r.name()?;
    }
    let e = r.expr()?;
    if is_def {
        r.expect(")")?;
    }
    if r.at != r.tokens.len() {
        return Err(Error::Syntax);
    }
    let v = eval(&e, &None, world)?;
    if is_def {
        world.insert(name.clone(), v);
        return Ok(name);
    }
    Ok(match v {
        Value::Number(n) => n.to_string(),
        Value::Fn(..) => "function".to_string(),
    })
}

fn main() {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    let mut world = World::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        match run(line, &mut world) {
            Ok(s) => println!("{s}"),
            Err(e) => println!("error: {e}"),
        }
    }
}
