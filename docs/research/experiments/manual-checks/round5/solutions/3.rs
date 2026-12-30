use std::io::Read;

enum Pattern {
    Any,
    Set(bool, Vec<(char, char)>),
    Then(Box<Pattern>, Box<Pattern>),
    Or(Box<Pattern>, Box<Pattern>),
    Repeat(Box<Pattern>, char),
}

struct Parser {
    p: Vec<char>,
    at: usize,
}

fn plain(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit()
}

impl Parser {
    fn here(&self) -> char {
        self.p.get(self.at).copied().unwrap_or('\0')
    }
    fn either(&mut self) -> Option<Pattern> {
        let mut x = self.row()?;
        while self.here() == '|' {
            self.at += 1;
            x = Pattern::Or(Box::new(x), Box::new(self.row()?));
        }
        Some(x)
    }
    fn row(&mut self) -> Option<Pattern> {
        let mut x = self.part()?;
        while self.at < self.p.len() && self.here() != '|' && self.here() != ')' {
            x = Pattern::Then(Box::new(x), Box::new(self.part()?));
        }
        Some(x)
    }
    fn part(&mut self) -> Option<Pattern> {
        let c = self.here();
        self.at += 1;
        let x = match c {
            '.' => Pattern::Any,
            '(' => {
                let x = self.either()?;
                if self.here() != ')' {
                    return None;
                }
                self.at += 1;
                x
            }
            '[' => {
                let not = self.here() == '^';
                if not {
                    self.at += 1;
                }
                let mut set = vec![];
                while self.here() != ']' {
                    let a = self.here();
                    self.at += 1;
                    let mut b = a;
                    if self.here() == '-' {
                        b = *self.p.get(self.at + 1)?;
                        self.at += 2;
                    }
                    if !plain(a) || !plain(b) || a > b {
                        return None;
                    }
                    set.push((a, b));
                }
                self.at += 1;
                if set.is_empty() {
                    return None;
                }
                Pattern::Set(not, set)
            }
            c if plain(c) => Pattern::Set(false, vec![(c, c)]),
            _ => return None,
        };
        if matches!(self.here(), '*' | '+' | '?') {
            self.at += 1;
            return Some(Pattern::Repeat(Box::new(x), self.p[self.at - 1]));
        }
        Some(x)
    }
}

impl Pattern {
    fn after(&self, text: &[char], from: &[bool]) -> Vec<bool> {
        let mut to = vec![false; from.len()];
        match self {
            Pattern::Any | Pattern::Set(..) => {
                for (i, c) in text.iter().enumerate() {
                    let fits = match self {
                        Pattern::Set(not, set) => set.iter().any(|(a, b)| a <= c && c <= b) != *not,
                        _ => true,
                    };
                    to[i + 1] = from[i] && fits;
                }
            }
            Pattern::Then(a, b) => return b.after(text, &a.after(text, from)),
            Pattern::Or(a, b) => {
                let (x, y) = (a.after(text, from), b.after(text, from));
                for i in 0..to.len() {
                    to[i] = x[i] || y[i];
                }
            }
            Pattern::Repeat(a, how) => {
                let mut new = from.to_vec();
                loop {
                    new = a.after(text, &new);
                    let mut more = false;
                    for i in 0..to.len() {
                        new[i] &= !to[i];
                        to[i] |= new[i];
                        more |= new[i];
                    }
                    if !more || *how == '?' {
                        break;
                    }
                }
                if *how != '+' {
                    for i in 0..to.len() {
                        to[i] |= from[i];
                    }
                }
            }
        }
        to
    }
}

fn main() {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    for l in text.lines().filter(|l| !l.is_empty()) {
        let (p, t) = l.split_once(' ').unwrap_or((l, ""));
        let mut parser = Parser { p: p.chars().collect(), at: 0 };
        match parser.either().filter(|_| parser.at == parser.p.len()) {
            None => println!("error: pattern"),
            Some(p) => {
                let t: Vec<char> = t.chars().collect();
                let mut from = vec![false; t.len() + 1];
                from[0] = true;
                match p.after(&t, &from).iter().rposition(|x| *x) {
                    Some(n) => println!("{n}"),
                    None => println!("none"),
                }
            }
        }
    }
}
