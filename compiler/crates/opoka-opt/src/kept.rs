//! What earlier builds have made of functions. The optimised form of a function is used again if everything is as it was that the
//! optimiser can see while it works on that function:
//!
//! - its own code, and that of all functions that can be reached from it, by calls, by addresses and through tables;
//! - which of those have been optimised before it, which are at the same time, and which come later (only in circles is any not before);
//! - whether each of them has a single call in the whole program;
//! - the data that all of them refer to, the target and the features of the processor.
//!
//! A place in the source is a number of lines from the start of a function there, so a function stays the same if it moves. The
//! optimiser copies places and does nothing else with them.
//!
//! All of that is in the key of a function. The other inputs are the rules, the sizes and the version of the optimiser, which belong to
//! one build of the compiler, whose results are kept apart from those of others. `Options::recheck` does the work again anyway, and
//! compares.

use crate::calls::Calls;
use opoka_lir::*;
use blake3::{Hash, Hasher};
use rustc_hash::FxHashMap as HashMap;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

/// Optimised functions by their keys, from an earlier build and for the next one.
#[derive(Default)]
pub struct Kept {
    earlier: HashMap<[u8; 32], Vec<u8>>,
    now: Mutex<HashMap<[u8; 32], Vec<u8>>>,
}

impl Kept {
    /// What `write` has made. Anything else gives nothing.
    pub fn read(mut bytes: &[u8]) -> Kept {
        let mut earlier = HashMap::default();
        while let Some((key, rest)) = bytes.split_first_chunk::<32>()
            && let Some((size, rest)) = rest.split_first_chunk::<4>()
            && let Some((text, rest)) = rest.split_at_checked(u32::from_le_bytes(*size) as usize) {
                earlier.insert(*key, text.to_vec());
                bytes = rest;
            }
        Kept { earlier, now: Mutex::default() }
    }
    /// What this build has used and made, for the next one.
    pub fn write(&self) -> Vec<u8> {
        let now = self.now.lock().expect("nobody panics with it");
        let mut all: Vec<_> = now.iter().collect();
        all.sort();
        let mut out = Vec::new();
        for (key, text) in all {
            out.extend(key);
            out.extend((text.len() as u32).to_le_bytes());
            out.extend(text);
        }
        out
    }
    /// How many functions this build has used from an earlier one, and how many there are.
    pub fn used(&self) -> (usize, usize) {
        let now = self.now.lock().expect("nobody panics with it");
        (now.keys().filter(|k| self.earlier.contains_key(*k)).count(), now.len())
    }
}

/// The keys of the functions of a module, and names by which the kept ones refer to others.
pub struct Keys {
    keys: Vec<Hash>,
    /// The module with nothing but names and types: names that do not change if something else in the program does.
    names: Module,
    functions: HashMap<String, Func>,
    data: HashMap<String, DataId>,
    starts: Starts,
}

/// Where functions start in the source.
struct Starts {
    /// For each file the lines and what is there, by its place in `names`. The first is the file itself.
    of: Vec<Vec<(u32, usize)>>,
    names: Vec<String>,
    /// The file and the line for a name.
    at: HashMap<String, (u32, u32)>,
}

impl Starts {
    fn new(m: &Module, names: &Module) -> Starts {
        // Instances of one function start at the same place.
        let mut first: BTreeMap<(u32, u32), String> = m.files.iter().enumerate().map(|(i, f)| ((i as u32, 0), format!("file {f}"))).collect();
        for (f, name) in m.functions.iter().zip(&names.functions) {
            if let Some(place) = f.place.filter(|p| p.1 > 0) {
                first.entry(place).and_modify(|n| if name.name < *n { n.clone_from(&name.name) }).or_insert_with(|| name.name.clone());
            }
        }
        let mut of = vec![Vec::new(); m.files.len()];
        for (i, (file, line)) in first.keys().enumerate() {
            of[*file as usize].push((*line, i));
        }
        let at = first.iter().map(|(p, name)| (name.clone(), *p)).collect();
        Starts { of, names: first.into_values().collect(), at }
    }

    /// A line as a number of lines from the last start before it, counted from 1. No place stays none.
    fn relative(&self, used: &mut Vec<usize>, file: &mut u32, line: &mut u32) {
        if *line > 0 {
            let of = &self.of[*file as usize];
            let (start, name) = of[of.partition_point(|s| s.0 <= *line) - 1];
            (*file, *line) = (place(used, name), *line - start + 1);
        }
    }
}

impl Keys {
    /// The keys, or none if two things would have the same name.
    pub fn new(m: &Module, calls: &Calls) -> Option<Keys> {
        let names = names_of(m);
        let starts = Starts::new(m, &names);
        // What every function sees.
        let mut all = Hasher::new();
        for part in [m.target.name, &m.features.to_string()] {
            add(&mut all, part.as_bytes());
        }
        let data = data_with_all_behind(m, &names);
        // What there is to say about each function by itself.
        let own: Vec<Hash> = opoka_target::together((0..m.functions.len()).collect(), |_, i: usize| {
            let f = &m.functions[i];
            let mut h = all.clone();
            let mut f = Function { name: names.functions[i].name.clone(), ..f.clone() };
            let mut used = Vec::new();
            places(&mut f, &mut |file, line| starts.relative(&mut used, file, line));
            add(&mut h, names.show(&f).as_bytes());
            used.iter().for_each(|s| add(&mut h, starts.names[*s].as_bytes()));
            h.update(&[(calls.count[i] == 1) as u8]);
            for d in data_of(&f) {
                h.update(data[d].as_bytes());
            }
            h.finalize()
        });
        let (order, circle) = crate::calls::in_order(&calls.reach);
        let mut members: Vec<Vec<usize>> = vec![Vec::new(); circle.iter().max().map_or(0, |c| *c as usize + 1)];
        order.iter().for_each(|f| members[circle[f.index()] as usize].push(f.index()));
        let mut keys = vec![blake3::hash(b""); m.functions.len()];
        // The highest group of all functions behind one, itself included.
        let mut highest = vec![0; members.len()];
        // Circles are numbered after everything that they lead to.
        for (c, inside) in members.iter_mut().enumerate() {
            inside.sort_by(|a, b| names.functions[*a].name.cmp(&names.functions[*b].name));
            let outside = |i: &usize| calls.reach[*i].iter().copied().filter(|g| circle[*g] as usize != c);
            highest[c] = inside.iter().map(|i| calls.level[*i]).chain(inside.iter().flat_map(outside).map(|g| highest[circle[g] as usize])).max().unwrap_or(0);
            let mut h = Hasher::new();
            for &i in inside.iter() {
                add(&mut h, names.functions[i].name.as_bytes());
                h.update(own[i].as_bytes());
                h.update(&not_before(i, calls, &names, inside.len() > 1 || outside(&i).any(|g| highest[circle[g] as usize] >= calls.level[i])));
                for g in &calls.reach[i] {
                    add(&mut h, names.functions[*g].name.as_bytes());
                    if circle[*g] as usize != c {
                        h.update(keys[*g].as_bytes());
                    }
                }
            }
            let whole = h.finalize();
            for &i in inside.iter() {
                let mut h = Hasher::new();
                h.update(whole.as_bytes());
                add(&mut h, names.functions[i].name.as_bytes());
                keys[i] = h.finalize();
            }
        }
        let functions: HashMap<_, _> = names.functions.iter().enumerate().map(|(i, f)| (f.name.clone(), Func(i as u32))).collect();
        let data: HashMap<_, _> = names.data.iter().enumerate().map(|(i, d)| (d.name.clone(), DataId(i as u32))).collect();
        let different = functions.len() == m.functions.len() && data.len() == m.data.len() && starts.at.len() == starts.names.len();
        different.then_some(Keys { keys, names, functions, data, starts })
    }

    /// The optimised form of each function that an earlier build has made.
    pub fn find(&self, m: &Module, kept: &Kept) -> Vec<Option<Function>> {
        opoka_target::together((0..m.functions.len()).collect(), |_, i: usize| {
            let key = self.keys[i].as_bytes();
            let text = kept.earlier.get(key)?;
            let f = self.read(text, &m.functions[i])?;
            kept.now.lock().expect("nobody panics with it").insert(*key, text.clone());
            Some(f)
        })
    }

    fn read(&self, text: &[u8], now: &Function) -> Option<Function> {
        let mut m = parse(std::str::from_utf8(text).ok()?).ok()?;
        let starts = m.files.iter().map(|n| self.starts.at.get(n).copied()).collect::<Option<Vec<(u32, u32)>>>()?;
        let functions = m.functions.iter().map(|f| self.functions.get(&f.name).copied()).collect::<Option<Vec<Func>>>()?;
        let data = m.data.iter().map(|d| self.data.get(&d.name).copied()).collect::<Option<Vec<DataId>>>()?;
        let mut f = m.functions.swap_remove(0);
        renumber(&mut f, &mut |g| *g = functions[g.index()], &mut |d| *d = data[d.index()]);
        places(&mut f, &mut |file, line| if *line > 0 {
            let start = starts[*file as usize];
            (*file, *line) = (start.0, start.1 + *line - 1);
        });
        f.name = now.name.clone();
        Some(f)
    }

    /// Keeps what has been made of a function. What the text form does not say is not kept.
    pub fn put(&self, i: Func, f: &Function, kept: &Kept) {
        let (mut functions, mut data) = (vec![i], Vec::new());
        let mut own = Function { name: self.names.functions[i.index()].name.clone(), ..f.clone() };
        renumber(&mut own, &mut |g| *g = Func(place(&mut functions, *g)), &mut |d| *d = DataId(place(&mut data, *d)));
        let mut used = Vec::new();
        places(&mut own, &mut |file, line| self.starts.relative(&mut used, file, line));
        let files = used.iter().map(|s| self.starts.names[*s].clone()).collect();
        let declared = functions[1..].iter().map(|g| self.names.functions[g.index()].clone());
        let data = data.iter().map(|d| self.names.data[d.index()].clone()).collect();
        let m = Module { target: self.names.target, features: self.names.features.clone(), files, data, functions: std::iter::once(own).chain(declared).collect(), types: Vec::new() };
        let text = m.to_string().into_bytes();
        if self.read(&text, f).as_ref() == Some(f) {
            kept.now.lock().expect("nobody panics with it").insert(*self.keys[i.index()].as_bytes(), text);
        }
    }
}

/// The place of something in a list, to which it is added if it is new.
fn place<T: PartialEq>(list: &mut Vec<T>, x: T) -> u32 {
    let i = list.iter().position(|y| *y == x).unwrap_or(list.len());
    if i == list.len() {
        list.push(x);
    }
    i as u32
}

fn add(h: &mut Hasher, bytes: &[u8]) {
    h.update(&(bytes.len() as u64).to_le_bytes()).update(bytes);
}

/// The functions behind one that have not been optimised before it, and whether they are at the same time or later. There are none
/// if it is known that nothing is `possible`.
fn not_before(i: usize, calls: &Calls, names: &Module, possible: bool) -> [u8; 32] {
    let mut found: BTreeSet<(&str, bool)> = BTreeSet::new();
    if possible {
        let (mut seen, mut open) = (vec![false; calls.reach.len()], vec![i]);
        while let Some(f) = open.pop() {
            for &g in &calls.reach[f] {
                if !std::mem::replace(&mut seen[g], true) {
                    open.push(g);
                    if g != i && calls.level[g] >= calls.level[i] {
                        found.insert((&names.functions[g].name, calls.level[g] > calls.level[i]));
                    }
                }
            }
        }
    }
    let mut h = Hasher::new();
    for (name, later) in found {
        add(&mut h, name.as_bytes());
        h.update(&[later as u8]);
    }
    *h.finalize().as_bytes()
}

/// The module without the insides of its functions and data, with names that follow from what is named. What other parts of a program
/// see keeps its own name.
fn names_of(m: &Module) -> Module {
    let (functions, data) = crate::parts::names(m);
    let functions = m.functions.iter().zip(functions).map(|(f, name)| Function {
        name: if f.linkage == Linkage::Local { name } else { f.name.clone() },
        shown: f.shown.clone(),
        linkage: Linkage::Import,
        signature: f.signature.clone(),
        attributes: Attributes { section: None, ..f.attributes.clone() },
        ..Function::default()
    });
    let data = m.data.iter().zip(data).map(|(d, name)| Data { name: if d.linkage == Linkage::Local { name } else { d.name.clone() }, linkage: Linkage::Import, writable: d.writable, align: d.align, ..Data::default() });
    Module { target: m.target, features: m.features.clone(), files: Vec::new(), data: data.collect(), functions: functions.collect(), types: Vec::new() }
}

/// The data that a function refers to.
fn data_of(f: &Function) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    for x in f.blocks.iter().flat_map(|b| &b.insts) {
        if let Some(Address { base: Base::Data(d), .. }) = x.op.address() {
            out.insert(d.index());
        }
        if let Op::Asm(a) = &x.op {
            out.extend(a.symbols().filter_map(|s| if let Symbol::Data(d, _) = s { Some(d.index()) } else { None }));
        }
    }
    out
}

/// For each piece of data a hash of what it has, and of all other data that its addresses lead to.
fn data_with_all_behind(m: &Module, names: &Module) -> Vec<Hash> {
    let own: Vec<Hash> = m.data.iter().enumerate().map(|(i, d)| {
        let mut h = Hasher::new();
        add(&mut h, names.data[i].name.as_bytes());
        add(&mut h, format!("{:?} {} {} {:?}", d.linkage, d.writable, d.align, d.section).as_bytes());
        add(&mut h, &d.bytes);
        for (at, s) in &d.addresses {
            let (name, k) = match s {
                Symbol::Func(g) => (&names.functions[g.index()].name, 0),
                Symbol::Data(e, k) => (&names.data[e.index()].name, *k),
            };
            add(&mut h, format!("{at} {k} {name}").as_bytes());
        }
        h.finalize()
    }).collect();
    let next = |i: usize| m.data[i].addresses.iter().filter_map(|a| if let Symbol::Data(e, _) = a.1 { Some(e.index()) } else { None });
    (0..m.data.len()).map(|i| {
        if next(i).next().is_none() {
            return own[i];
        }
        let (mut seen, mut open) = (BTreeSet::from([i]), vec![i]);
        while let Some(d) = open.pop() {
            open.extend(next(d).filter(|e| seen.insert(*e)));
        }
        let mut behind: Vec<&[u8; 32]> = seen.iter().filter(|d| **d != i).map(|d| own[*d].as_bytes()).collect();
        behind.sort();
        let mut h = Hasher::new();
        h.update(own[i].as_bytes());
        behind.into_iter().for_each(|b| { h.update(b); });
        h.finalize()
    }).collect()
}

/// Changes the files and lines that a function refers to.
fn places(f: &mut Function, change: &mut dyn FnMut(&mut u32, &mut u32)) {
    if let Some((file, line)) = &mut f.place {
        change(file, line);
    }
    for b in &mut f.blocks {
        for at in b.insts.iter_mut().map(|x| &mut x.at).chain([&mut b.at]) {
            change(&mut at.file, &mut at.line);
        }
    }
}

/// Changes the numbers of the functions and of the data that a function refers to.
fn renumber(f: &mut Function, functions: &mut dyn FnMut(&mut Func), data: &mut dyn FnMut(&mut DataId)) {
    for x in f.blocks.iter_mut().flat_map(|b| &mut b.insts) {
        match &mut x.op {
            Op::Func(h) | Op::Call(Callee::Known(h), _) => functions(h),
            Op::Asm(a) => a.symbols_mut().for_each(|s| match s {
                Symbol::Func(h) => functions(h),
                Symbol::Data(d, _) => data(d),
            }),
            op => if let Some(Address { base: Base::Data(d), .. }) = op.address_mut() {
                data(d);
            }
        }
    }
}
