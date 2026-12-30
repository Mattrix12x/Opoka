use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;

type Cell = (u8, u8);

enum Formula {
    Number(i64),
    Cell(Cell),
    Sum(Cell, Cell),
    Two(u8, Box<Formula>, Box<Formula>),
}

struct Parser<'a> {
    s: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn here(&mut self) -> u8 {
        while self.s.get(self.at) == Some(&b' ') {
            self.at += 1;
        }
        self.s.get(self.at).copied().unwrap_or(0)
    }
    fn take(&mut self, c: u8) -> Option<()> {
        if self.here() != c {
            return None;
        }
        self.at += 1;
        Some(())
    }
    fn digits(&mut self) -> &str {
        let from = self.at;
        while self.s.get(self.at).is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        std::str::from_utf8(&self.s[from..self.at]).unwrap()
    }
    fn cell(&mut self) -> Option<Cell> {
        let c = self.here();
        if !c.is_ascii_uppercase() {
            return None;
        }
        self.at += 1;
        let n = self.digits();
        if n.is_empty() || n.len() > 2 || n.starts_with('0') {
            return None;
        }
        Some((c, n.parse().ok()?))
    }
    fn value(&mut self) -> Option<Formula> {
        let c = self.here();
        if c.is_ascii_digit() {
            return Some(Formula::Number(self.digits().parse().ok()?));
        }
        if c == b'(' {
            self.at += 1;
            let x = self.added()?;
            self.take(b')')?;
            return Some(x);
        }
        if self.s[self.at..].starts_with(b"sum") {
            self.at += 3;
            self.take(b'(')?;
            let a = self.cell()?;
            self.take(b':')?;
            let b = self.cell()?;
            self.take(b')')?;
            if a.0 > b.0 || a.1 > b.1 {
                return None;
            }
            return Some(Formula::Sum(a, b));
        }
        Some(Formula::Cell(self.cell()?))
    }
    fn times(&mut self) -> Option<Formula> {
        let mut x = self.value()?;
        while let c @ (b'*' | b'/') = self.here() {
            self.at += 1;
            x = Formula::Two(c, Box::new(x), Box::new(self.value()?));
        }
        Some(x)
    }
    fn added(&mut self) -> Option<Formula> {
        let mut x = self.times()?;
        while let c @ (b'+' | b'-') = self.here() {
            self.at += 1;
            x = Formula::Two(c, Box::new(x), Box::new(self.times()?));
        }
        Some(x)
    }
}

fn square(a: Cell, b: Cell) -> impl Iterator<Item = Cell> {
    (a.0..=b.0).flat_map(move |c| (a.1..=b.1).map(move |n| (c, n)))
}

fn leads(f: &Formula, to: &mut Vec<Cell>) {
    match f {
        Formula::Number(_) => {}
        Formula::Cell(c) => to.push(*c),
        Formula::Sum(a, b) => to.extend(square(*a, *b)),
        Formula::Two(_, a, b) => {
            leads(a, to);
            leads(b, to);
        }
    }
}

struct Sheet {
    cells: BTreeMap<Cell, Option<Formula>>,
    done: HashMap<Cell, Result<i64, String>>,
}

impl Sheet {
    fn circle(&self, c: Cell) -> bool {
        let mut seen = HashSet::new();
        let mut open = vec![];
        let more = |c: Cell, open: &mut Vec<Cell>| {
            if let Some(Some(f)) = self.cells.get(&c) {
                leads(f, open);
            }
        };
        more(c, &mut open);
        while let Some(x) = open.pop() {
            if x == c {
                return true;
            }
            if seen.insert(x) {
                more(x, &mut open);
            }
        }
        false
    }
    fn cell(&mut self, c: Cell) -> Result<i64, String> {
        if let Some(v) = self.done.get(&c) {
            return v.clone();
        }
        let v = match self.cells.get(&c) {
            None => return Ok(0),
            Some(None) => Err("syntax".to_string()),
            Some(_) if self.circle(c) => Err("circle".to_string()),
            Some(_) => {
                let f = self.cells.get_mut(&c).unwrap().take().unwrap();
                let v = self.run(&f);
                self.cells.insert(c, Some(f));
                v
            }
        };
        self.done.insert(c, v.clone());
        v
    }
    fn fetch(&mut self, c: Cell) -> Result<i64, String> {
        self.cell(c).map_err(|_| format!("needs {}{}", c.0 as char, c.1))
    }
    fn run(&mut self, f: &Formula) -> Result<i64, String> {
        let overflow = || "overflow".to_string();
        match f {
            Formula::Number(n) => Ok(*n),
            Formula::Cell(c) => self.fetch(*c),
            Formula::Sum(a, b) => {
                let mut n: i64 = 0;
                for c in square(*a, *b) {
                    n = n.checked_add(self.fetch(c)?).ok_or_else(overflow)?;
                }
                Ok(n)
            }
            Formula::Two(how, a, b) => {
                let (a, b) = (self.run(a)?, self.run(b)?);
                match how {
                    b'+' => a.checked_add(b),
                    b'-' => a.checked_sub(b),
                    b'*' => a.checked_mul(b),
                    _ if b == 0 => return Err("division by zero".to_string()),
                    _ => a.checked_div(b),
                }
                .ok_or_else(overflow)
            }
        }
    }
}

fn main() {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    let mut s = Sheet { cells: BTreeMap::new(), done: HashMap::new() };
    for l in text.lines().filter(|l| !l.is_empty()) {
        let (c, f) = l.split_once('=').unwrap();
        let c = c.trim();
        let mut p = Parser { s: f.as_bytes(), at: 0 };
        let tree = p.added().filter(|_| p.here() == 0 && p.at == p.s.len());
        s.cells.insert((c.as_bytes()[0], c[1..].parse().unwrap()), tree);
    }
    for c in s.cells.keys().copied().collect::<Vec<_>>() {
        match s.cell(c) {
            Ok(n) => println!("{}{} = {n}", c.0 as char, c.1),
            Err(e) => println!("{}{} error: {e}", c.0 as char, c.1),
        }
    }
}
