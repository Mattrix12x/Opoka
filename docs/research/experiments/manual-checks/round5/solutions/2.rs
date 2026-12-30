use std::collections::{BTreeMap, HashMap};
use std::fmt::Display;
use std::hash::Hash;
use std::io::Read;

struct Groups<T> {
    index: HashMap<T, usize>,
    things: Vec<T>,
    parent: Vec<usize>,
    size: Vec<usize>,
    joins: Vec<usize>,
}

impl<T: Hash + Ord + Clone> Groups<T> {
    fn new() -> Self {
        Groups { index: HashMap::new(), things: vec![], parent: vec![], size: vec![], joins: vec![] }
    }
    fn root(&self, mut i: usize) -> usize {
        while self.parent[i] != i {
            i = self.parent[i];
        }
        i
    }
    fn find(&self, a: &T) -> Option<usize> {
        self.index.get(a).map(|i| self.root(*i))
    }
    fn add(&mut self, a: &T) -> usize {
        if let Some(i) = self.index.get(a) {
            return self.root(*i);
        }
        let i = self.things.len();
        self.index.insert(a.clone(), i);
        self.things.push(a.clone());
        self.parent.push(i);
        self.size.push(1);
        i
    }
    fn join(&mut self, a: &T, b: &T) -> Option<usize> {
        let (mut x, mut y) = (self.add(a), self.add(b));
        if x == y {
            return None;
        }
        if self.size[x] < self.size[y] {
            std::mem::swap(&mut x, &mut y);
        }
        self.parent[y] = x;
        self.size[x] += self.size[y];
        self.joins.push(y);
        Some(self.size[x])
    }
    fn same(&self, a: &T, b: &T) -> bool {
        a == b || self.find(a).is_some_and(|x| self.find(b) == Some(x))
    }
    fn size(&self, a: &T) -> usize {
        self.find(a).map_or(1, |x| self.size[x])
    }
    fn undo(&mut self) -> bool {
        let Some(y) = self.joins.pop() else { return false };
        let x = self.parent[y];
        self.size[x] -= self.size[y];
        self.parent[y] = y;
        true
    }
    fn list(&self) -> Vec<Vec<T>> {
        let mut all: BTreeMap<usize, Vec<T>> = BTreeMap::new();
        for (i, t) in self.things.iter().enumerate() {
            all.entry(self.root(i)).or_default().push(t.clone());
        }
        let mut all: Vec<Vec<T>> = all.into_values().filter(|g| g.len() > 1).collect();
        all.iter_mut().for_each(|g| g.sort());
        all.sort();
        all
    }
}

fn run<T: Hash + Ord + Clone + Display>(lines: std::str::Lines, read: impl Fn(&str) -> T) {
    let mut g: Groups<T> = Groups::new();
    for l in lines {
        let w: Vec<&str> = l.split_whitespace().collect();
        match w[..] {
            ["join", a, b] => match g.join(&read(a), &read(b)) {
                Some(n) => println!("{n}"),
                None => println!("already"),
            },
            ["same", a, b] => println!("{}", if g.same(&read(a), &read(b)) { "yes" } else { "no" }),
            ["size", a] => println!("{}", g.size(&read(a))),
            ["undo"] => println!("{}", if g.undo() { "undone" } else { "nothing to undo" }),
            ["list"] => {
                let all = g.list();
                for x in &all {
                    println!("{}", x.iter().map(|t| t.to_string()).collect::<Vec<_>>().join(" "));
                }
                if all.is_empty() {
                    println!("none");
                }
            }
            _ => {}
        }
    }
}

fn main() {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    let mut lines = text.lines();
    if lines.next() == Some("numbers") {
        run(lines, |x| x.parse::<i64>().unwrap());
    } else {
        run(lines, |x| x.to_string());
    }
}
