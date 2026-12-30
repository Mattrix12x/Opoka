//! Sets of small numbers, and what a value depends on.

/// A set of small numbers.
#[derive(Clone, PartialEq, Default, Debug)]
pub(crate) struct Set(Vec<u64>);

impl Set {
    pub fn one(i: usize) -> Set {
        let mut s = Set::default();
        s.insert(i);
        s
    }
    pub fn insert(&mut self, i: usize) {
        if self.0.len() <= i / 64 {
            self.0.resize(i / 64 + 1, 0);
        }
        self.0[i / 64] |= 1 << (i % 64);
    }
    pub fn remove(&mut self, i: usize) {
        if let Some(w) = self.0.get_mut(i / 64) {
            *w &= !(1 << (i % 64));
        }
    }
    pub fn has(&self, i: usize) -> bool {
        self.0.get(i / 64).is_some_and(|w| w >> (i % 64) & 1 == 1)
    }
    /// Whether something was new.
    pub fn add(&mut self, other: &Set) -> bool {
        if self.0.len() < other.0.len() {
            self.0.resize(other.0.len(), 0);
        }
        let mut changed = false;
        for (a, b) in self.0.iter_mut().zip(&other.0) {
            changed |= *b & !*a != 0;
            *a |= b;
        }
        changed
    }
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|w| *w == 0)
    }
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.iter().enumerate().flat_map(|(i, w)| (0..64).filter(move |b| w >> b & 1 == 1).map(move |b| i * 64 + b))
    }
}

impl FromIterator<usize> for Set {
    fn from_iter<I: IntoIterator<Item = usize>>(items: I) -> Set {
        let mut out = Set::default();
        items.into_iter().for_each(|i| out.insert(i));
        out
    }
}

/// What a value depends on: a set for each spot of its type (MEM-17). No sets at all: it depends on
/// nothing.
pub(crate) type Value = Vec<Set>;

pub(crate) fn all(v: &[Set]) -> Set {
    let mut out = Set::default();
    v.iter().for_each(|s| { out.add(s); });
    out
}

/// The same for `n` spots. Where the numbers differ, nothing says which belongs to which.
pub(crate) fn fit(v: Value, n: usize) -> Value {
    match (v.len(), n) {
        (a, b) if a == b => v,
        (_, 0) => Vec::new(),
        (0, _) => vec![Set::default(); n],
        _ => vec![all(&v); n],
    }
}

/// Adds sets spot by spot. Returns whether something was new.
pub(crate) fn join(into: &mut Value, v: &[Set]) -> bool {
    if into.len() < v.len() {
        into.resize(v.len(), Set::default());
    }
    let mut changed = false;
    for (a, b) in into.iter_mut().zip(v) {
        changed |= a.add(b);
    }
    changed
}
